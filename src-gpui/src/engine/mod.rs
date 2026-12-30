//! 実エンジンとのつなぎ。`AudioHost`（親の処理）を、画面とは別のスレッドで動かす。
//!
//! - 命令は1本のスレッドが受付順に実行する。`AudioHost` の命令は応答を待つので、画面のスレッドでは呼ばない。
//! - 通知は `AudioHost::set_event_sink`（中核 API の `EventSink`）で、届いた順のまま受ける。
//! - メーターは届くたびに画面へ送らず、最新の値だけを置く。画面が描画の周期で読む。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use auralyn_core::event::{EmitError, Event, EventSink};
use auralyn_ui_model::buffer_trial::{TrialFailure, TrialStartOutcome};
use auralyn_ui_model::connect::{self, AppSource, Device, Input, Output, Purpose, Routing, Saved};
use auralyn_ui_model::diagnostics::{self, Health, Stats};
use auralyn_ui_model::measurement::{self, Measurement, Quality, Take};
use auralyn_ui_model::music::cable_loops;
use auralyn_ui_model::peak::{Limit, Lookahead, Peak};
use auralyn_ui_model::profile::{import_name, Entry as ProfileEntry, ImportIssue};
use auralyn_ui_model::rack::{self, Candidate};
use auralyn_ui_model::recovery::Hold;
use auralyn_ui_model::session::{Side, Unapplied};
use auralyn_ui_model::sound::{Change, DeEsser, NoiseMode, Preset, Reverb, Singing, Sound};
use auralyn_ui_model::start_failure::{saved_unreadable, StartFailure};
use auralyn_ui_model::voice_check::{
    Device as ListenDevice, Envelope, Listening, Playback, Recording, Source as VoiceSource,
    State as VoiceState, MAX_MS,
};
use vst_host_lib::audio::{ActiveAudioConfig, AudioHost};
use vst_host_lib::audio_engine::builtin::Request as BuiltinRequest;
use vst_host_lib::audio_engine::core::noise_learning::{Request as MeasureRequest, Snapshot};
use vst_host_lib::audio_engine::deesser::DeEsserParams;
use vst_host_lib::audio_engine::peak_protection::Config as PeakConfig;
use vst_host_lib::audio_engine::reverb::ReverbParams;
use vst_host_lib::audio_engine::singing::SingingParams;
use vst_host_lib::audio_engine::true_peak_limiter::Config as TruePeakConfig;
use vst_host_lib::ipc::{ChannelRouting, OutputRouting, RestorePluginRequest};
use vst_host_lib::obs::{self, ReachReceipt};
use vst_host_lib::vst_host::{presets, scanner};
use vst_host_lib::{devices, input};

use crate::store;

mod events;
mod live;
mod mix;
mod modes;
mod post_mix;
mod preparation;
pub use auralyn_ui_model::connect::StartWith;
pub use preparation::Observation;
mod output;
mod profile;
pub use output::Levels;
mod slots;
mod sound;
mod voice;

use events::on_event;
pub use mix::MixAction;
pub use modes::ModeAction;
pub use post_mix::{PostAction, Witness};

#[derive(Debug, Clone)]
pub enum Command {
    Leave(Purpose),
    /// 保存した入出力の設定で開始する。
    Start,
    /// 選んだ機器で開始する。開始できると、その設定が保存される（`last_audio_config.json`）。
    StartWith(StartWith),
    /// 読めていない VST を除いて開始する（`None` は保存した入出力）。読めていない枠と保存してある設定は、並びに残す。
    StartAllowMissing(Option<StartWith>),
    /// 音声エンジンが落ちたあと、保存した入出力で始め直す。`Some` の VST は読まずに並びへ残す。
    Recover(Option<Hold>),
    /// 機器の一覧と保存した設定を読む（キャッシュがあれば再利用）。
    ListDevices,
    /// キャッシュを破棄して機器の一覧を再走査する（接続マップの「再確認」など）。
    RefreshDevices,
    /// ASIO の入力チャンネルごとの信号を送らせるか。届いたピークは `Notice::ChannelLevels`。
    ChannelScan(bool),
    /// 通過確認テスト（エンジン側独立 −24 dB 一時減衰）を開始する。
    StartPassThroughTest {
        test_id: u64,
        duration_secs: u32,
    },
    /// 通過確認テストの一時減衰を解除する（`muted` や `output_gain` は変えない）。
    CancelPassThroughTest,
    /// 動いている接続のまま、入力のペアだけを替えて始め直す（替えた割り当ては保存される）。
    UseInputPair([usize; 2]),
    /// 動いている接続を、選び直した機器で始め直す。始まらなければ元の接続へ戻す（`UseInputPair` と同じ）。
    Restart(StartWith),
    /// 音切れ改善のための非永続バッファ段階試行を開始する（`last_audio_config.json`・履歴は書き換えない）。
    StartBufferTrial {
        trial_id: u64,
        buffer_size: u32,
    },
    /// 非永続バッファ試行中の現在設定を初めて永続化する（「このまま使う」）。
    CommitBufferTrial {
        trial_id: u64,
    },
    /// 非永続バッファ試行を中止し、元の完全構成へ戻す（「元に戻す」）。
    RollbackBufferTrial {
        trial_id: u64,
    },
    Stop,
    SetMute(bool),
    SetBypass(bool),
    SetInputGain(f32),
    SetOutputGain(f32),
    /// 追加の候補を探す（スキャン）。命令のスレッドとは別のスレッドで行う。
    ScanPlugins,
    /// 読み込めなかった VST の1つを、もう一度調べる（パス）。結果は `Notice::Catalog`。
    RetryPluginScan(String),
    /// 並びの末尾に足す。
    AddPlugin(Candidate),
    RemovePlugin(String),
    /// 読めていない VST を、並びの同じ位置でもう一度読む。
    ReloadMissing,
    /// 前の子が落ちた知らせが、次の子の開始よりあとに届いた。並びと音づくりをまだ読み直していなければ、読み直す。
    Refill,
    /// 並びの1つを、その位置へ動かす。
    MovePlugin {
        id: String,
        to: usize,
    },
    SetPluginEnabled {
        id: String,
        enabled: bool,
    },
    SetPluginMuted {
        id: String,
        muted: bool,
    },
    /// VST ごとの音量（倍率、0〜2）。スライダーを離したとき（キーでは1歩ごと）に送る。
    SetPluginGain {
        id: String,
        gain: f32,
    },
    /// スライダーを動かしている間の VST の音量。エンジンへ送るだけで、並びの書き換えも保存もしない（離したときの `SetPluginGain` で行う）。
    PreviewPluginGain {
        id: String,
        gain: f32,
    },
    OpenEditor(String),
    /// 音づくりの今の設定を読む。
    ReadSound,
    /// 音づくりの1つの操作。エンジンが持つ今の設定に重ね、変わった区画（ノイズ低減・声を整える）だけを送って保存する。
    SetSound(Change),
    /// スライダーを動かしている間の音づくり。エンジンへ送るだけで、読み直しも保存もしない（離したときの `SetSound` で行う）。
    PreviewSound(Change),
    /// ノイズ低減の ON/OFF を、いまのエンジンの値から反転する（ショートカット）。
    ToggleNoise,
    /// 大きな音を抑える（ピーク保護）か、配信用 true-peak 制限の今の状態を読む。
    ReadPeak(Limit),
    /// 周囲の音の測定を読む・始める・止める・採用する。結果は `Notice::Measurement`。
    Measure(measurement::Action),
    /// プリセット（`presets/`）の一覧を読む。結果は `Notice::Profiles`。
    ListProfiles,
    /// 今の VST の並び・ノイズ低減・声を整える設定を、新しいプリセットとして保存する（接続は含めない）。
    /// `with_vst` が偽なら VST を含めない（切り替えても VST はそのまま）。
    SaveProfile {
        name: String,
        with_vst: bool,
    },
    /// プリセットを今の設定で上書きする。VST を含めるかは、そのプリセットのまま。結果は `Notice::ProfileFile`。
    OverwriteProfile(String),
    /// プリセットを別の名前で複製する。結果は `Notice::ProfileFile`。
    DuplicateProfile(String),
    /// プリセットの名前を変える（並びと歌・雑談の役目も）。
    RenameProfile {
        from: String,
        to: String,
    },
    /// プリセットを並びの1つ上か下へ動かす。
    MoveProfile {
        name: String,
        up: bool,
    },
    /// 構成の VST の並び・ノイズ低減・声を整える設定を読む（接続は変えない）。
    /// 読む前の状態は退避へ保存する。`restore` は退避から戻すとき（戻すときは退避し直さない）。
    ApplyProfile {
        name: String,
        restore: bool,
    },
    /// ボイスチェックの録音を始める（最大 `voice_check::MAX_MS`）。状態は `Notice::Recording`。
    Record,
    StopRecording,
    /// 録った音を WAV で保存する。保存できたら `Notice::RecordingSaved`。
    SaveRecording {
        source: VoiceSource,
        path: PathBuf,
    },
    /// 試聴（配信に乗らない別の出力先での再生）。結果は `Notice::Listening`。
    Listen(Listen),
    /// 音声処理の稼働統計を読む。結果は `Notice::Stats`。
    ReadStats,
    /// ホームの「接続の確認」のために音声の状態を読む。結果は `Notice::Preparation`（印はそのまま返す）。
    ReadPreparation(Option<u64>),
    /// 配信用の出力（`live.rs`）。`None` は読むだけ、`Some` は保存・反映。
    LiveOutput(Option<auralyn_ui_model::live_output::Draft>),
    /// 配信ミックス（`mix.rs`）。
    Mix(MixAction),
    /// 歌・雑談モード（`modes.rs`）。
    Modes(ModeAction),
    /// ミックス後の VST（`post_mix.rs`）。変える操作には、画面が見た世代を付ける（`MainView::send` が付ける）。
    PostMix(PostAction, Option<Witness>),
    /// 読み込めなかった VST の記録を消す（次のスキャンで確かめ直す）。結果は `Notice::ExclusionsCleared`。
    ClearExclusions,
    /// 構成のファイルを消す。
    DeleteProfile(String),
    /// 構成をファイルへ書き出す。接続は含めない。結果は `Notice::ProfileFile`。
    ExportProfile {
        name: String,
        path: PathBuf,
    },
    /// ファイルの構成を、ファイルの中の名前で取り込む。同じ名前があれば上書きせず、取り込まない。結果は `Notice::ProfileFile`。
    ImportProfile(PathBuf),
    /// 制限の ON/OFF。天井と復帰時間は今の値のまま。音声が動いているときだけ受け付けられる。
    SetPeak(Limit, bool),
    /// 制限の天井（dBFS）と復帰時間（ms）。ON/OFF は今のまま。音声が動いているときだけ受け付けられる。
    SetPeakLimits {
        limit: Limit,
        ceiling_db: f32,
        release_ms: f32,
    },
    /// スライダーを動かしている間の天井と復帰時間。エンジンへ送るだけで、画面へは知らせない（離したときの `SetPeakLimits` で読み直す）。
    PreviewPeakLimits {
        limit: Limit,
        ceiling_db: f32,
        release_ms: f32,
    },
    /// 並びと各 VST の中の設定を保存する。VST の窓を閉じたときはエンジンが自分で送る。
    /// 終了の前は、保存し終えたことを返事で受ける。
    SaveRack(Option<flume::Sender<()>>),
    /// VST の窓の表示中に、エンジンが送ってきた中の設定（`EditorStates`）を保存する。異常終了に備える。
    KeepEditorStates,
    /// OBS への到達確認のテスト音（`obs_link`）。結果は `Notice` でなく、渡された口へ返す。
    ReachTone(ToneStep, flume::Sender<Result<ReachReceipt, String>>),
}

#[derive(Debug, Clone)]
pub enum ToneStep {
    Play(u32),
    Stop(Box<ReachReceipt>),
}

impl Command {
    /// 続けて届いた同じ種類の音量は、最後の値だけを送る（スライダーを動かしている間の詰まりを防ぐ）。
    fn supersedes(&self, earlier: &Command) -> bool {
        matches!(
            (self, earlier),
            (Command::SetInputGain(_), Command::SetInputGain(_))
                | (Command::SetOutputGain(_), Command::SetOutputGain(_))
        ) || matches!(
            (self, earlier),
            (Command::SetPluginGain { id, .. }, Command::SetPluginGain { id: other, .. }) if id == other
        ) || matches!(
            (self, earlier),
            (
                Command::SetPluginGain { id, .. } | Command::PreviewPluginGain { id, .. },
                Command::PreviewPluginGain { id: other, .. }
            ) if id == other
        ) || matches!(
            (self, earlier),
            (Command::SetPeakLimits { limit, .. }, Command::SetPeakLimits { limit: other, .. }) if limit == other
        ) || matches!(
            (self, earlier),
            (
                Command::SetPeakLimits { limit, .. } | Command::PreviewPeakLimits { limit, .. },
                Command::PreviewPeakLimits { limit: other, .. }
            ) if limit == other
        ) || matches!(
            (self, earlier),
            (Command::PreviewSound(change), Command::PreviewSound(other))
                if std::mem::discriminant(change) == std::mem::discriminant(other)
        ) || matches!(
            (self, earlier),
            (
                    Command::Measure(measurement::Action::Read),
                    Command::Measure(measurement::Action::Read)
                )
                | (
                    Command::Listen(Listen::Status),
                    Command::Listen(Listen::Status)
                )
                | (Command::LiveOutput(None), Command::LiveOutput(None))
                | (
                    Command::Modes(ModeAction::Read),
                    Command::Modes(ModeAction::Read)
                )
                // 連打したショートカットは最後の押下だけ。
                | (
                    Command::Modes(ModeAction::Shortcut(_)),
                    Command::Modes(ModeAction::Shortcut(_))
                )
                // OBS のシーンが続けて替わったら、最後のシーンの分だけ（途中のシーンの VST を読み込まない）。
                | (
                    Command::Modes(ModeAction::Scene(_)),
                    Command::Modes(ModeAction::Scene(_))
                )
                | (
                    Command::PostMix(PostAction::Read, _),
                    Command::PostMix(PostAction::Read, _)
                )
        ) || matches!(
            (self, earlier),
            (
                Command::PostMix(PostAction::Gain { id, .. }, _),
                Command::PostMix(PostAction::Gain { id: other, .. }, _)
            ) if id == other
        ) || matches!(
            (self, earlier),
            (
                Command::PostMix(PostAction::Gain { id, .. } | PostAction::PreviewGain { id, .. }, _),
                Command::PostMix(PostAction::PreviewGain { id: other, .. }, _)
            ) if id == other
        ) || {
            use auralyn_ui_model::mix::Change::{MusicGain, VoiceGain};
            matches!(
                (self, earlier),
                (
                    Command::Mix(MixAction::Levels(VoiceGain(_))),
                    Command::Mix(MixAction::Levels(VoiceGain(_)))
                ) | (
                    Command::Mix(MixAction::Levels(MusicGain(_))),
                    Command::Mix(MixAction::Levels(MusicGain(_)))
                )
            )
        } || matches!(
            (self, earlier),
            (
                Command::Mix(MixAction::Levels(change) | MixAction::Preview(change)),
                Command::Mix(MixAction::Preview(other))
            ) if std::mem::discriminant(change) == std::mem::discriminant(other)
        )
    }
}

/// 試聴の操作。
#[derive(Debug, Clone)]
pub enum Listen {
    /// 試聴を用意し、出力先の一覧を読む。前のセッションは閉じたものとして扱う。
    Open,
    Devices,
    Status,
    Play {
        recording_id: u64,
        device_id: String,
        source: VoiceSource,
        looped: bool,
    },
    /// 鳴らしている音（加工前・加工後）とループを替える。
    Change {
        source: VoiceSource,
        looped: bool,
    },
    Stop,
    Close,
}

/// 構成の書き出し・読み込みの結果。名前は構成の名前。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileFile {
    /// 構成を適用した（`restore` は適用する前へ戻した）。
    Applied {
        name: String,
        restore: bool,
    },
    /// 今の設定で上書きした。
    Overwritten(String),
    /// `from` を `to` の名前で複製した。
    Duplicated {
        from: String,
        to: String,
    },
    Exported(String),
    Imported(String),
    NotImported(ImportIssue),
}

#[derive(Debug, Clone)]
pub enum Notice {
    Changed(Workspace),
    /// 使い道の切り替えや、使い道の違う開始を受けられなかった。
    ChangeFailed(SwitchFailure),
    /// 読めていない VST があるので開始しなかった。中身は断った開始の指定（`None` は保存した入出力）。
    MissingPlugins(Option<Box<StartWith>>),
    Ready,
    /// 「接続の確認」の状態。`None` は読めなかった（読む間に条件が変わったときも）。
    Preparation {
        observation: Option<Observation>,
        confirm: Option<u64>,
    },
    Started {
        /// 始まった子の世代（`AudioHost::engine_generation`）。
        engine: u64,
        input: Option<String>,
        output: Option<String>,
        /// 動き始めた接続（始めるのに失敗して戻したときは、元の接続）。
        connection: Option<Saved>,
        /// 動いている接続が ASIO の機器なら、その入力のペア（`connect::running_asio_pair`）。
        asio_pair: Option<[usize; 2]>,
        /// 実際に開始されたバッファサイズ（ASIO 固定バッファ照合・段階試行の基準値）。
        buffer_size: Option<u32>,
        /// 実際に開始されたサンプルレート（予想遅延差の算出に使う）。
        sample_rate: Option<u32>,
    },
    /// 非永続バッファ試行の開始応答（要求一致・ドライバー固定復元済み・失敗）。
    BufferTrialStarted {
        trial_id: u64,
        result: Result<TrialStartOutcome, TrialFailure>,
    },
    /// バッファ試行の確定保存（「このまま使う」）の結果。
    BufferTrialCommitted {
        trial_id: u64,
        result: Result<(), String>,
    },
    /// バッファ試行のロールバック（「元に戻す」）の結果。
    BufferTrialRolledBack {
        trial_id: u64,
        result: Result<(), TrialFailure>,
    },
    Stopped,
    /// 入力チャンネルごとのピーク（`Command::ChannelScan` の間だけ）。
    ChannelLevels(Vec<f32>),
    /// 世代・連番付きのチャンネル探索サンプル（全ゼロ抑止なし）。
    ChannelScanSample {
        generation: u64,
        seq: u64,
        peaks: Vec<f32>,
    },
    /// 通過確認テスト開始要求へのエンジン応答。
    PassThroughStarted {
        test_id: u64,
        result: Result<(), String>,
    },
    /// 子の異常・ストリームの異常。音声は止まっている。
    StreamError(String),
    Muted(bool),
    /// 失敗していた音量を反映できた。
    VolumeApplied(Side),
    /// 音量を反映できなかった（向きと、エンジンの文）。
    VolumeFailed(Side, String),
    Bypassed(bool),
    /// VST の並び（上から音が通る順）。変わるたびに全体を送る。
    Rack(Vec<Slot>),
    /// 音づくりの今の設定（エンジンが受け付けた結果）。
    Sound(Sound),
    /// 制限の状態。`None` は読めない（音声が止まっているときも読めない）。
    /// `answered` は変えた命令への返事（断られたときを含む）。読み直しだけなら `false`。
    Peak {
        limit: Limit,
        peak: Option<Peak>,
        answered: bool,
    },
    /// 周囲の音の測定。`None` は読めない（音声が止まっているときも読めない）。
    Measurement(Option<Measurement>),
    /// 保存した構成の一覧。
    Profiles(Vec<ProfileEntry>),
    /// ボイスチェックの録音の状態。
    Recording(Recording),
    /// 録り終えた音の包絡（加工前・加工後）。
    Envelope(Envelope),
    RecordingSaved,
    /// 試聴の様子。失敗したときは理由。
    Listening(Result<Listening, String>),
    /// 稼働統計。`stats` が `None` は読めなかった（音声が止まっているときは、すべて 0 で届く）。
    /// `mix` は配信ミックスの診断で、読めた項目だけ入る。
    Stats {
        stats: Option<Stats>,
        mix: diagnostics::Mix,
    },
    ExclusionsCleared(Result<(), String>),
    /// 配信用の出力の状態。`Err` は読めない・断られた理由。
    Live(Result<auralyn_ui_model::live_output::Live, String>),
    /// 配信用の出力の保存の結果（`Err` は断られた理由）。このあと読んだ状態が `Live` で届く。
    LiveSaved(Result<(), String>),
    /// 配信ミックスの状態。`Err` は読めなかった理由。
    Mix(Result<auralyn_ui_model::mix::Mix, String>),
    /// 配信ミックスを変える操作の結果（`Err` は断られた理由）。このあと状態が `Mix` で届く。
    MixDone(Result<(), String>),
    /// 歌・雑談モードの状態。`Err` は読めなかった理由。
    Modes(Result<auralyn_ui_model::live_modes::LiveModes, String>),
    /// 歌・雑談モードを変える操作の結果（`Err` は断られた理由）。このあと状態が `Modes` で届く。
    ModesDone(Result<(), String>),
    /// ミックス後の VST の状態と並び。`Err` は読めなかった理由。
    PostMix(Result<(auralyn_ui_model::post_mix::PostMix, Vec<Slot>), String>),
    /// ミックス後の VST を変える操作の結果（`Err` は断られた理由）。このあと状態が `PostMix` で届く。
    PostMixDone(Result<(), String>),
    /// オケに選べる起動中のアプリ。
    MixApps(Result<Vec<auralyn_ui_model::mix::App>, String>),
    /// 構成の書き出し・読み込みが終わった（失敗は `Failed`）。
    ProfileFile(ProfileFile),
    /// スキャンの結果。失敗したときは理由。
    Catalog(Result<CatalogSnapshot, String>),
    /// VST の画面を開けなかった。並びは変えていないので、画面はその VST を切るなどの手当てを出せる。
    EditorFailed {
        id: String,
        name: String,
        message: String,
    },
    /// プリセットの名前を変えた（ショートカットと OBS の割り当ても付け替える）。
    PresetRenamed {
        from: String,
        to: String,
    },
    /// プリセットを消した（ショートカットと OBS の割り当ても外す）。
    PresetDeleted(String),
    /// 命令が失敗した。画面は直前の状態に戻す。
    Failed {
        command: &'static str,
        message: String,
    },
    /// 開始に失敗した。中身はエンジンの原文で、画面が原因を見分ける（`start_failure`）。
    NotStarted(String),
    /// 音楽の再生元と出力先が同じ仮想ケーブルなので、開始も始め直しもしなかった（`loops`）。
    CableLoop,
    /// 音声エンジンが落ちた。音は止まっている。
    EngineExited(auralyn_ui_model::recovery::Exit),
    /// 開始の命令を実行し始めた（このあとに結果が届く）。命令が順番を待つ間に子が落ちて画面が停止中に戻っていても、
    /// 結果を待ち直す（待たないと、このあとの `Started` を落ちる前の知らせとして捨てる。#1091）。
    Starting,
    /// 保存した入力がアプリの音声なので、自動では開始しなかった（アプリの名前）。
    AppNotResumed(String),
    /// 保存した入出力の設定がない。
    Unconfigured,
    /// 停止に失敗した。音声は流れたまま。
    StopFailed(String),
    /// 機器の一覧を読めなかった（理由は `Failed` で届く）。
    DevicesFailed,
    Devices {
        devices: Vec<Device>,
        saved: Option<Saved>,
        /// 使い道ごとに、最後に始めた接続。
        remembered: Vec<Saved>,
    },
}

/// スキャンで分かったこと。
#[derive(Debug, Clone)]
pub struct CatalogSnapshot {
    /// 追加の候補。
    pub candidates: Vec<Candidate>,
    /// 探さなかった追加のフォルダー。
    pub skipped_roots: Vec<scanner::SkippedScanRoot>,
    /// 読み込めなかった VST。
    pub failures: Vec<rack::ScanFailure>,
}

/// 使い道を切り替えられなかった理由。画面がその言語の文にする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchFailure {
    /// VST の切り替えが進んでいる。
    Busy,
    /// 音声を停止できなかった。
    StopFailed,
    /// 開始の指定の使い道が、開いている設定と違う。
    PurposeMismatch,
    /// そのほかの失敗（技術的な原文）。
    Detail(String),
}

impl From<anyhow::Error> for SwitchFailure {
    fn from(error: anyhow::Error) -> Self {
        Self::Detail(format!("{error:#}"))
    }
}

impl From<std::io::Error> for SwitchFailure {
    fn from(error: std::io::Error) -> Self {
        Self::Detail(error.to_string())
    }
}

impl From<serde_json::Error> for SwitchFailure {
    fn from(error: serde_json::Error) -> Self {
        Self::Detail(error.to_string())
    }
}

/// 並びの1つの VST。
#[derive(Debug, Clone)]
pub struct Slot {
    /// 子が付けた ID。読めていない枠では、画面で見分けるためだけの仮の ID。
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub muted: bool,
    /// 音量の倍率（0〜2）。
    pub gain: f32,
    /// 保存にはあるが、子に読めていない（ファイルが無いなど）。画面では削除だけができる。
    pub loaded: bool,
    /// 読んだ子の世代（`loaded` のときだけ意味がある）。
    child: u64,
    path: String,
    class_id: Option<String>,
    /// 最後に保存した VST の中の設定。子が落ちたあとの読み直しに使う。
    state: Option<String>,
}

/// もういない子に読んだ枠の `Slot::child`。
const NO_CHILD: u64 = u64::MAX;

impl Slot {
    /// VST のファイルの場所（画面に出す）。
    pub fn path(&self) -> &str {
        &self.path
    }

    /// 音を消している（読めていて、通していて、ミュートしている）。
    pub fn silenced(&self) -> bool {
        rack::silences(self.loaded, self.enabled, self.muted)
    }

    fn request(&self) -> RestorePluginRequest {
        RestorePluginRequest {
            path: self.path.clone(),
            state: self.state.clone(),
            bypassed: !self.enabled,
            muted: self.muted,
            gain: self.gain,
            class_id: self.class_id.clone(),
        }
    }
}

/// 並びの保存先（設定のフォルダの中）。
const RACK_FILE: &str = "gpui_rack.json";
/// 音づくりの保存先。
const SOUND_FILE: &str = "gpui_sound.json";
/// 最後に始めた接続の保存先。
const CONNECTION_FILE: &str = "last_audio_config.json";

/// メーターの値。`seq` が進んだときだけ画面が読む（`take`）。レベルは最新の値、下げた量と発声は
/// 画面が前に読んでから届いたぶんを重ねる（読む前に次の通知が来ても、短いピークと発声を落とさない）。
#[derive(Default, Clone, Copy)]
pub struct LevelSlot {
    pub seq: u64,
    pub input: [f32; 2],
    pub output: [f32; 2],
    /// 出力音量・ピーク保護・ミュートの前の値。テスト音などで子が送らないときは無い。
    pub processed: Option<[f32; 2]>,
    /// 各段が掛けたゲイン（dB）の、前に読んでから一番強く下げた値。働いていない段は無い。
    pub reductions: vst_host_lib::ipc::StageReductions,
    /// ノイズ低減の前の音の発声の判定の、前に読んでから1度でも話したか。最後の通知で声向けの処理を
    /// 通していなければ無い（灯りの保持を捨てる合図なので、前の発声より優先する）。
    pub speech: Option<bool>,
    pub received_at: Option<Instant>,
    /// 画面が読んだ。次の通知で下げた量と発声を重ね直す。
    taken: bool,
}

impl LevelSlot {
    /// 画面が読む。下げた量と発声は、次の通知から重ね直す。
    pub fn take(&mut self) -> Self {
        self.taken = true;
        *self
    }

    fn add(&mut self, reductions: vst_host_lib::ipc::StageReductions, speech: Option<bool>) {
        if std::mem::take(&mut self.taken) {
            self.reductions = reductions;
            self.speech = speech;
            return;
        }
        // 両方あれば強いほう（負の大きいほう）、片方だけならそれ。
        let stronger = |held: Option<f32>, new: Option<f32>| match (held, new) {
            (Some(held), Some(new)) => Some(held.min(new)),
            (held, new) => held.or(new),
        };
        self.reductions.noise = stronger(self.reductions.noise, reductions.noise);
        self.reductions.voice = stronger(self.reductions.voice, reductions.voice);
        self.reductions.peak = stronger(self.reductions.peak, reductions.peak);
        self.speech = speech.map(|speaking| speaking || self.speech == Some(true));
    }
}

pub struct Engine {
    pub workspace: Workspace,
    commands: flume::Sender<Command>,
    pub notices: flume::Receiver<Notice>,
    pub levels: Arc<Mutex<LevelSlot>>,
    /// OBS の同期調整で、対象を読んだときの音声の条件を確かめる手がかり。
    pub timing: vst_host_lib::obs_timing::Conditions,
    /// まだ効かせていない緊急ミュート。制御のスレッドが長い命令の途中でも見る。
    urgent_mute: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
pub struct Workspace {
    pub purpose: Purpose,
    pub dir: PathBuf,
    pub levels: Levels,
}

impl Workspace {
    pub(crate) fn load(root: &Path, purpose: Purpose) -> anyhow::Result<Self> {
        let dir = crate::workspace::prepare(root, purpose)?;
        let levels = Levels::load(&dir)?;
        // 破損した保存を既定値で置き換えない。ホストを作る前に検査する。
        for file in checked_files(purpose) {
            if dir.join(file).try_exists()? {
                check_saved(&dir, file, purpose)?;
            }
        }
        Ok(Self {
            purpose,
            dir,
            levels,
        })
    }

    /// 開けない原因になる壊れた保存だけを `.bad` へ退けて、退けた先を返す。中身は消さない。
    /// 対象は全体の記録と、`purpose` があればその使い道の保存。読めないファイルは動かさず `Err`。
    pub fn quarantine_broken(
        root: &Path,
        purpose: Option<Purpose>,
    ) -> anyhow::Result<Vec<PathBuf>> {
        let mut moved = crate::workspace::quarantine_records(root)?;
        let Some(purpose) = purpose else {
            return Ok(moved);
        };
        let dir = crate::workspace::dir(root, purpose);
        for file in checked_files(purpose) {
            let path = dir.join(file);
            if !path.try_exists()? {
                continue;
            }
            // 権限などで読めないものは、壊れているとは限らないので退けない。
            std::fs::read(&path)?;
            if check_saved(&dir, file, purpose).is_err() {
                moved.push(crate::workspace::move_to_bad(&path)?);
            }
        }
        Ok(moved)
    }

    /// 壊れた音量ファイル（`gpui_levels.json`）を退避した直後に、安全のためミュート状態で初期化する。
    /// 既定値の 100%・ミュート解除のまま意図せず音が鳴るのを防ぐ。
    pub fn mute_after_levels_quarantine(
        root: &Path,
        purpose: Option<Purpose>,
        moved: &[PathBuf],
    ) -> anyhow::Result<()> {
        let Some(purpose) = purpose else {
            return Ok(());
        };
        let levels_prefix = format!("{}.bad", output::LEVELS_FILE);
        let levels_moved = moved.iter().any(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&levels_prefix))
        });
        if !levels_moved {
            return Ok(());
        }
        let dir = crate::workspace::dir(root, purpose);
        let safe = Levels {
            muted: true,
            ..Levels::default()
        };
        safe.save(&dir)
    }
}

/// 開く前に中身を確かめる保存。音づくりは音楽では読まないので確かめない。
fn checked_files(purpose: Purpose) -> impl Iterator<Item = &'static str> {
    [
        output::LEVELS_FILE,
        RACK_FILE,
        SOUND_FILE,
        CONNECTION_FILE,
        crate::preset_file::FILE,
    ]
    .into_iter()
    .filter(move |&file| purpose == Purpose::Voice || file != SOUND_FILE)
}

/// 使い道のフォルダにある保存の1つが、壊れていないかを確かめる。
fn check_saved(dir: &Path, file: &str, purpose: Purpose) -> anyhow::Result<()> {
    let read = || std::fs::read(dir.join(file));
    match file {
        output::LEVELS_FILE => {
            Levels::load(dir)?;
        }
        RACK_FILE => {
            serde_json::from_slice::<Vec<RestorePluginRequest>>(&read()?)?;
        }
        SOUND_FILE => anyhow::ensure!(
            sound::sound_from_json(&serde_json::from_slice(&read()?)?).is_some(),
            "{file}"
        ),
        CONNECTION_FILE => {
            let config: ActiveAudioConfig = serde_json::from_slice(&read()?)?;
            anyhow::ensure!(
                !config.host.trim().is_empty()
                    && config.input_source.is_some()
                    && ui_purpose(crate::usage_file::purpose_of(&config)) == purpose,
                "{file}"
            );
        }
        _ => {
            crate::preset_file::load_strict(dir)?;
        }
    }
    Ok(())
}

impl Engine {
    pub fn start(root: PathBuf, purpose: Purpose) -> anyhow::Result<Self> {
        let workspace = Workspace::load(&root, purpose)?;
        crate::workspace::remember(&root, purpose)?;
        Ok(Self::open(root, workspace))
    }

    pub fn open(root: PathBuf, workspace: Workspace) -> Self {
        let (commands, command_rx) = flume::unbounded();
        let listener_commands = commands.downgrade();
        let (notice_tx, notices) = flume::unbounded();
        let levels = Arc::new(Mutex::new(LevelSlot::default()));
        let listener_levels = levels.clone();
        let listener_notices = notice_tx.clone();
        let exited = Arc::new(AtomicBool::new(false));
        let listener_exited = exited.clone();
        let dead = Arc::new(AtomicU64::new(0));
        let listener_dead = dead.clone();
        let urgent_mute = Arc::new(AtomicBool::new(false));
        let control_urgent_mute = urgent_mute.clone();
        let saved = workspace.clone();
        let editor_states = EditorStates::default();
        let mut host = AudioHost::new(saved.dir.clone());
        let timing = vst_host_lib::obs_timing::conditions(&host);
        std::thread::Builder::new()
            .name("gpui-control".into())
            .spawn(move || {
                let exited_generation = host.exited_generation();
                host.set_event_sink(Arc::new(Sink {
                    levels: listener_levels,
                    notices: listener_notices,
                    exited: listener_exited,
                    dead: listener_dead,
                    exited_generation,
                    commands: listener_commands,
                    editor_states: editor_states.clone(),
                }));
                let mut control =
                    Control::new(host, root, &saved, notice_tx, exited, control_urgent_mute);
                control.editor_states = editor_states;
                control.dead = dead;
                control.run(command_rx);
            })
            .expect("制御のスレッドを起動できません");
        Self {
            workspace,
            commands,
            notices,
            levels,
            timing,
            urgent_mute,
        }
    }

    pub fn send(&self, command: Command) {
        // 利用者があとから解除を頼んだら、まだ効かせていない緊急ミュートは取り下げる。
        if matches!(command, Command::SetMute(false)) {
            self.urgent_mute.store(false, Ordering::SeqCst);
        }
        let _ = self.commands.send(command);
    }

    /// 緊急ミュート。順番待ちの命令（使い道の切り替えなど）の途中でも効くように、印を立ててから命令も送る。
    pub fn request_urgent_mute(&self) {
        self.urgent_mute.store(true, Ordering::SeqCst);
        self.send(Command::SetMute(true));
    }

    /// 別のスレッドから命令を送る口（OBS の到達確認のテスト音）。弱い口なので、画面が閉じればエンジンは終わる。
    pub fn sender(&self) -> flume::WeakSender<Command> {
        self.commands.downgrade()
    }

    /// 終了の前に、並びと VST の中の設定を保存し終えるのを待つ。エンジンが応えなければ数秒で諦める。
    pub fn save_before_quit(&self) {
        let (done, saved) = flume::bounded(1);
        self.send(Command::SaveRack(Some(done)));
        let _ = saved.recv_timeout(Duration::from_secs(5));
    }
}

/// ミュートを入れるのに失敗したときの `Notice::Failed` の名前。解除の失敗と分け、別の手段を先に案内する。
pub const MUTE_ON: &str = "set_global_mute_on";
/// ミュートの解除に失敗したときの名前。
pub const MUTE_OFF: &str = "set_global_mute";

/// 中核の出来事の受け口（`auralyn_core::event::EventSink`）。名前・本文・順序はそのまま。
/// reader などのスレッドから同期で呼ばれるので、待たずに戻る。
struct Sink {
    levels: Arc<Mutex<LevelSlot>>,
    notices: flume::Sender<Notice>,
    /// 子が落ちたが、どの子かは分からない（応答の期限切れなど）。次の開始は空の子で始まるので、VST を読み直す。
    exited: Arc<AtomicBool>,
    /// 落ちた子のうち、いちばん新しい世代。今の子と比べるので、前の子の遅れた知らせとは取り違えない。
    dead: Arc<AtomicU64>,
    /// 知らせを受けている間だけ、落ちた子の世代（分からなければ 0）。
    exited_generation: Arc<AtomicU64>,
    /// VST の窓を閉じたら保存を頼む。弱い参照にして、画面が閉じたら命令のスレッドが終わるようにする。
    commands: flume::WeakSender<Command>,
    editor_states: EditorStates,
}

/// 窓の表示中にエンジンが送ってきた、まだ並びに残していない VST の設定（ID ごとに最後の1つ）。
/// 命令の列に載せず別に持つのは、停止などで取り直したあとに、それより古い設定を捨てるため。
type EditorStates = Arc<Mutex<std::collections::HashMap<String, String>>>;

impl EventSink for Sink {
    fn send(&self, event: Event) -> Result<(), EmitError> {
        let mut payload = event
            .payload::<serde_json::Value>()
            .map_err(EmitError::Serialize)?;
        if event.name() == "audio-engine-exited" {
            // 0 なら、ホストが応答の期限切れで終わらせた子で、世代は分からない。
            let generation = self.exited_generation.load(Ordering::SeqCst);
            if generation == 0 {
                self.exited.store(true, Ordering::SeqCst);
            } else {
                self.dead.fetch_max(generation, Ordering::SeqCst);
            }
            if let Some(exit) = payload.as_object_mut() {
                if generation > 0 {
                    exit.insert("generation".into(), generation.into());
                }
            }
        }
        if event.name() == "plugin-editor-closed" {
            if let Some(commands) = self.commands.upgrade() {
                let _ = commands.send(Command::SaveRack(None));
            }
        }
        if event.name() == "plugin-editor-state" {
            if let (Some(commands), Some(id), Some(state)) = (
                self.commands.upgrade(),
                payload["id"].as_str(),
                payload["state"].as_str(),
            ) {
                if let Ok(mut states) = self.editor_states.lock() {
                    states.insert(id.to_owned(), state.to_owned());
                }
                let _ = commands.send(Command::KeepEditorStates);
            }
        }
        on_event(event.name(), payload, &self.levels, &self.notices);
        Ok(())
    }
}

struct Control {
    host: AudioHost,
    notices: flume::Sender<Notice>,
    config_dir: PathBuf,
    rack: Vec<Slot>,
    /// 最後に読み直す前の ID（位置の順）。画面がまだ古い ID で送ってきた命令を、同じ位置の枠に当てる。
    renamed: Vec<String>,
    /// `Sink` と共有する。
    editor_states: EditorStates,
    /// 最後にエンジンから読んだ音づくりの設定。まだ読んでいなければ `None`。
    sound: Option<Sound>,
    /// `sound` を全部持っている子。
    sound_held: sound::Held,
    /// 保存を読めず、脇へ移せもしなかった。上書きして消さないよう、この起動の間は保存しない。
    read_only: bool,
    /// `Sink` と共有する。読むのは `child_gone`・`needs_refill` を通す。
    exited: Arc<AtomicBool>,
    dead: Arc<AtomicU64>,
    /// 落ちたあとの読み直しを済ませた子の世代（同じ終了で繰り返し読み直さない）。
    refilled: u64,
    /// 世代の分からない終了を片づけた回数（適用の途中で落ちたかを見分ける）。
    exits: u64,
    /// 子が落ちたあとの読み直しで、読まずに残す VST（`Command::Recover` の間だけ）。
    hold: Option<Hold>,
    /// 復旧の「再開」では、読めていない枠も読み直す（`Command::Recover` の間だけ）。
    retry_missing: bool,
    /// 「読めていない」枠に付けた仮の ID の数。仮の ID が本物や前の仮の ID と重ならないよう、数え続ける。
    placeholders: u64,
    root: PathBuf,
    purpose: Purpose,
    levels: Levels,
    /// 現在の全体バイパス（比較モード）状態。ASIO 子プロセス再生成時に復元する。
    bypassed: bool,
    protected: bool,
    levels_dirty: bool,
    /// 反映できていない音量。
    unapplied: Unapplied,
    /// 反映できていない出力音量を、次の開始で送る値にしてある。
    output_at_start: bool,
    /// 画面がチャンネルの信号を見ている。開始のたびに送り直す。
    channel_scan: bool,
    /// 試聴のセッション（`voice.rs`）。
    listen: voice::Session,
    /// 最後に読んだ配信ミックスの状態（世代と音量）。
    mixed: Option<vst_host_lib::mixing::Snapshot>,
    /// 歌・雑談モードの操作の通し番号（ホストが同じ窓の古い操作を断るのに使う）。
    modes_sequence: u64,
    /// 動いている間に VST ごと入れ替えている構成の名前と、退避から戻すときか（終われば `settle_profile` が知らせる）。
    applying: Option<(String, bool)>,
    /// 最後にかけた構成の名前（手で並び・音づくりを変えるまで）。同じ構成をかけ直すときは退避を上書きしない。
    applied_preset: Option<String>,
    /// `applied_preset` は途中まででかけ終えていない。落ちたあとの読み直しをはさんでも、かけ直すまで退避（かける前の状態）を残す。
    applied_part: bool,
    /// プリセットの並びと、歌・雑談の役目（`gpui_presets.json`）。
    order: auralyn_ui_model::profile::Order,
    /// 最後に読んだミックス後の VST の状態（世代）。
    posted: Option<vst_host_lib::post_mix::Snapshot>,
    /// この画面の操作だけで続けて進めたミックス後の VST の世代（`post_mix::Trail`）。
    trail: post_mix::Trail,
    /// 走査中の機器の一覧。待つ間も命令は受け付ける。
    scan: Option<Scan>,
    /// 画面が一覧を待っている。子が替わって走査が途切れたら、次に始まったときに頼み直す。
    devices_wanted: bool,
    /// 次の機器一覧取得でキャッシュを使わず再走査する（ASIO 再生成後・明示再検出用）。
    devices_force_refresh: bool,
    /// 現在の `audio_engine` 子プロセスで ASIO 開始を一度でも行ったか（初回起動の未接続機器等で不要な再生成をしないため）。
    asio_used_in_child: bool,
    /// まだ効かせていない緊急ミュート（`Engine` と共有する）。
    urgent_mute: Arc<AtomicBool>,
    /// 最後の開始が成功し、その後に止めていない。
    playing: bool,
    /// 非永続のバッファ試行セッション。確定保存または元構成への復元成功まで保持し、
    /// `Stop` や `leave`・手動再接続・入力ペア変更で未確定設定が永続化されるのを防ぐ。
    active_trial: Option<ActiveTrial>,
}

/// エンジン側で保持する未確定バッファ試行の復元情報。
struct ActiveTrial {
    trial_id: u64,
    /// 試行開始前の完全な動作構成（バッファ・周波数・ルーティングすべて復元する）。
    original: ActiveAudioConfig,
}

impl ActiveTrial {
    /// `leave` で `last_audio_config.json` を上書きしてよいか（未確定試行があれば禁止）。
    fn blocks_leave_persist(trial: &Option<Self>) -> bool {
        trial.is_some()
    }
}

struct Scan {
    ticket: devices::Scan,
    deadline: Instant,
    next_poll: Instant,
}

/// 機器の走査の様子を見に行く間隔と、あきらめるまでの時間。
const SCAN_POLL: Duration = Duration::from_millis(100);
const MODE_POLL: Duration = Duration::from_millis(10);
const SCAN_LIMIT: Duration = Duration::from_secs(35);

/// まとめて届いた命令を実行する順。後の同じ種類の命令で置き換わるものは飛ばし、ミュートは先に行う
/// （同じまとまりの音量の反映待ちに、緊急ミュートを待たせない）。
// shortcut: すでに実行中の命令（出力音量の反映待ち・子が落ちたあとの読み直し）の後ろでは、ミュートも待つ。
// 待ちが問題になったら、ミュートを命令のスレッドの外（子への直接の送信）で行う。
fn order(pending: &[Command]) -> Vec<&Command> {
    let kept = pending.iter().enumerate().filter(|(i, command)| {
        !pending[i + 1..]
            .iter()
            .any(|later| later.supersedes(command))
    });
    let (mute, rest): (Vec<_>, Vec<_>) = kept
        .map(|(_, command)| command)
        .partition(|command| matches!(command, Command::SetMute(_)));
    mute.into_iter().chain(rest).collect()
}

impl Control {
    fn new(
        host: AudioHost,
        root: PathBuf,
        workspace: &Workspace,
        notices: flume::Sender<Notice>,
        exited: Arc<AtomicBool>,
        urgent_mute: Arc<AtomicBool>,
    ) -> Self {
        Self {
            host,
            notices,
            config_dir: workspace.dir.clone(),
            rack: Vec::new(),
            renamed: Vec::new(),
            editor_states: Default::default(),
            listen: voice::Session::default(),
            mixed: None,
            modes_sequence: 0,
            applying: None,
            applied_preset: None,
            applied_part: false,
            dead: Arc::default(),
            refilled: 0,
            exits: 0,
            order: Default::default(),
            posted: None,
            trail: Default::default(),
            scan: None,
            devices_wanted: false,
            devices_force_refresh: false,
            asio_used_in_child: false,
            sound: None,
            sound_held: Default::default(),
            read_only: false,
            exited,
            hold: None,
            retry_missing: false,
            placeholders: 0,
            root,
            purpose: workspace.purpose,
            levels: workspace.levels,
            bypassed: false,
            protected: false,
            levels_dirty: false,
            unapplied: Unapplied::default(),
            output_at_start: false,
            channel_scan: false,
            urgent_mute,
            playing: false,
            active_trial: None,
        }
    }

    fn run(mut self, commands: flume::Receiver<Command>) {
        // 並びを先に読む。開始の前に VST を入れておけば、加工されない声が流れない。
        self.restore_saved();
        if self.purpose == Purpose::Voice {
            self.restore_sound();
        }
        self.load_order();
        if let Err(error) = self.protect() {
            self.fail("load_levels", error);
        }
        let ready = match self.host.read_saved_audio_config() {
            Ok(Some(_)) => Notice::Ready,
            Ok(None) => Notice::Unconfigured,
            Err(e) => Notice::NotStarted(saved_unreadable(&e.to_string())),
        };
        let _ = self.notices.send(ready);
        let mut flush = Instant::now();
        loop {
            // モードの VST の切替は、ホストが 10ms ごとの呼び出しで進める。
            let poll = if self.host.mode_vst_pending() {
                Some(MODE_POLL)
            } else {
                (self.scan.is_some() || self.levels_dirty).then_some(SCAN_POLL)
            };
            let first = if let Some(poll) = poll {
                match commands.recv_timeout(poll) {
                    Ok(command) => Some(command),
                    Err(flume::RecvTimeoutError::Timeout) => None,
                    Err(flume::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => break,
                }
            };
            if let Some(first) = first {
                let mut pending = vec![first];
                pending.extend(commands.try_iter());
                for command in order(&pending) {
                    if let Command::Leave(target) = command {
                        match self.leave(*target) {
                            Ok(next) => {
                                let notices = self.notices.clone();
                                drop(self);
                                let _ = notices.send(Notice::Changed(next));
                                return;
                            }
                            Err(failure) => {
                                // 切り替えの途中で押した緊急ミュートは、今の側に残す。
                                self.apply_urgent_mute();
                                self.flush_levels();
                                let _ = self.notices.send(Notice::ChangeFailed(failure));
                            }
                        }
                    } else {
                        self.execute(command);
                    }
                }
            }
            if self.levels_dirty && flush.elapsed() >= Duration::from_millis(300) {
                self.flush_levels();
                flush = Instant::now();
            }
            self.host.poll_mode_vst();
            self.settle_profile();
            self.poll_scan();
        }
    }

    fn flush_levels(&mut self) {
        match self.save_levels() {
            Ok(()) => self.levels_dirty = false,
            Err(e) => {
                self.fail("save_levels", e);
                // 次の操作・切替・終了で再試行する。書き込めない間に警告を連発しない。
                self.levels_dirty = false;
            }
        }
    }

    /// 今の設定を保存して音声を止め、`target` の設定を返す。失敗したら今の側に留まる。
    fn leave(&mut self, target: Purpose) -> Result<Workspace, SwitchFailure> {
        if self.host.mode_vst_pending() {
            return Err(SwitchFailure::Busy);
        }
        self.host.preflight_live_changes()?;
        let mut next = Workspace::load(&self.root, target)?;
        // 読めなかった並びは上書きしない。保存できないことを、切り替えられない理由にもしない。
        if !self.read_only {
            self.save_for_switch()?;
        }
        self.apply_urgent_mute();
        let saved = self.levels;
        self.save_levels()?;
        if let (Purpose::Voice, Some(sound)) = (self.purpose, self.sound) {
            store::write_atomic(
                &self.config_dir.join(SOUND_FILE),
                &serde_json::to_vec(&sound::sound_to_json(sound))?,
            )?;
        }
        if let Some(active) = self.running_config() {
            // 非永続バッファ試行が未確定のまま（停止後を含む）なら用途切替でも上書きしない。
            if !ActiveTrial::blocks_leave_persist(&self.active_trial) {
                store::write_atomic(
                    &self.config_dir.join(CONNECTION_FILE),
                    &serde_json::to_vec(&active)?,
                )?;
            }
            if let Err(e) = self.host.stop() {
                log::warn!("使い道の切り替えで停止できません: {e}");
                return Err(SwitchFailure::StopFailed);
            }
            if self.host.get_state().is_running {
                return Err(SwitchFailure::StopFailed);
            }
            let _ = self.notices.send(Notice::Stopped);
        }
        // 保存のあと（停止を待つ間）に押した緊急ミュートも、今の側に残す。
        self.apply_urgent_mute();
        if self.levels != saved {
            self.save_levels()?;
        }
        // 一方で緊急ミュートしたまま他方を開いても解除しない。停止できてから他方を書き換える。
        if self.levels.muted && !next.levels.muted {
            next.levels.muted = true;
            next.levels.save(&next.dir)?;
        }
        crate::workspace::remember(&self.root, target)?;
        Ok(next)
    }

    /// ASIO の開始失敗時、音楽鑑賞モードかつ既存子プロセスで ASIO を使用済みで、
    /// 操作ロック・プリセット切替・子クラッシュのいずれにも該当しないエンジン側開始失敗のときだけ
    /// 1 回だけ子プロセスを作り直して再試行する。
    fn start_with_asio_recycle(
        &mut self,
        config: ActiveAudioConfig,
        candidate_id: Option<String>,
        persist: bool,
        allow_recycle: bool,
    ) -> (anyhow::Result<vst_host_lib::audio::AudioConfig>, bool) {
        // 頼まれたミュートが効いていないまま、音を出し始めない。
        if let Err(e) = self.ensure_mute() {
            return (Err(e), false);
        }
        let had_existing_engine = self.host.get_state().is_running && !self.child_gone();
        let armed = self
            .host
            .live_modes(vst_host_lib::audio_engine::live_modes::Request::Snapshot)
            .is_ok_and(|s| s.armed);
        let pre_eligible = allow_recycle
            && should_recycle_asio_engine(AsioRecycleContext {
                purpose: self.purpose,
                host: &config.host,
                had_existing_engine,
                asio_used_in_child: self.asio_used_in_child,
                armed,
                mode_vst_pending: self.host.mode_vst_pending(),
                child_exited: false,
            });
        let mut recycled = false;
        let outcome = run_with_single_asio_recycle(
            self,
            |control, first_err| {
                // 1 回目の開始中に子がクラッシュした場合は既存のクラッシュ復旧導線へ譲る。
                let child_exited = control.child_gone();
                pre_eligible && !child_exited && is_asio_driver_start_error(first_err)
            },
            |control| {
                if persist {
                    input::start(&mut control.host, config.clone(), candidate_id.clone())
                } else {
                    input::start_trial(&mut control.host, config.clone(), candidate_id.clone())
                }
            },
            |control, first_err| {
                log::warn!(
                    "ASIO の開始に失敗したため音声エンジンを再生成して 1 回再試行します: {first_err}"
                );
                // 旧子プロセスが生存している間に、読み済み VST の最新状態を可能な範囲で退避する。
                let _ = control.capture_states(false);
                // ホスト側の安全ミュートや直前の緊急ミュートは必ず引き継ぐ（解除方向には変えない）。
                control.adopt_host_mute();
                control.apply_urgent_mute();
                // 意図的な再生成として終了するため、クラッシュ通知は出ない。
                control.host.kill_engine();
                control.asio_used_in_child = false;
                control.exited.store(true, Ordering::SeqCst);
                control.protected = false;
                // 音声開始前に新しい子プロセスへ音量・ミュート・ピーク保護・VST・音づくりを復元する。
                control.protect()?;
                if control.bypassed {
                    if let Err(e) = control.host.set_global_bypass(true) {
                        log::warn!(
                            "再生成後のバイパス復元に失敗したため比較モードを解除します: {e}"
                        );
                        control.bypassed = false;
                        let _ = control.notices.send(Notice::Bypassed(false));
                    }
                }
                control.recover();
                // ミュートの送信に失敗すると子が替わることがある。効いたのを確かめてから、並びが戻っているかを見る。
                control.apply_urgent_mute();
                control.ensure_mute()?;
                if control.child_gone() || control.needs_refill() {
                    anyhow::bail!(
                        "Failed to restore VST plugins after engine recycle (original: {first_err})"
                    );
                }
                recycled = true;
                Ok(())
            },
        );
        if outcome.is_ok() {
            self.output_started();
        }
        if outcome.is_ok() && config.host.eq_ignore_ascii_case("asio") {
            self.asio_used_in_child = true;
        }
        if recycled && outcome.is_ok() {
            // ドライバー側の新しいバッファ範囲をキャッシュ抜きで再取得して画面の選択肢へ反映する。
            self.devices_wanted = true;
            self.devices_force_refresh = true;
        }
        (outcome, recycled)
    }

    fn start_saved(&mut self) {
        let config = match self.host.read_saved_audio_config() {
            Ok(Some(config)) => config,
            Ok(None) => {
                let _ = self.notices.send(Notice::Unconfigured);
                return;
            }
            Err(e) => {
                let _ = self
                    .notices
                    .send(Notice::NotStarted(saved_unreadable(&e.to_string())));
                return;
            }
        };
        // 保存した設定は消さず、接続の画面で出力先を選び直してもらう。
        if config.input_source.is_none()
            || ui_purpose(crate::usage_file::purpose_of(&config)) != self.purpose
        {
            let _ = self.notices.send(Notice::Unconfigured);
            return;
        }
        if loops(&config) {
            let _ = self.notices.send(Notice::CableLoop);
            return;
        }
        let app = app_name(&config);
        let (input, output) = names(&config);
        let (result, _) = self.start_with_asio_recycle(config, None, true, true);
        let result = result.map(|_| ());
        // アプリの音声は、この起動の中で選んだアプリならホストが覚えている同じアプリで再開する。
        // 起動し直したあとは候補が無いので、選び直してもらう（既定のマイクにも替えない）。
        // 出力先やエンジンなどアプリのほかの原因は、ふつうの開始の失敗として知らせる。
        let reselect = |e: &anyhow::Error| StartFailure::of(&format!("{e:#}")) == StartFailure::App;
        if let (Some(name), Some(e)) = (app, result.as_ref().err().filter(|e| reselect(e))) {
            log::warn!("保存したアプリの音声で再開できません: {e}");
            let _ = self.notices.send(Notice::AppNotResumed(name));
            return;
        }
        // 保存済み構成からの通常開始が成功したときだけ未確定試行保護を解除する。
        if result.is_ok() {
            self.active_trial = None;
        }
        self.started(result, input, output);
    }

    /// 選んだ入力・出力・周波数・バッファ・チャンネルの割り当てで開始する。
    fn start_with(&mut self, start: StartWith) {
        let (config, candidate_id, input, output) = prepare(start);
        if loops(&config) {
            let _ = self.notices.send(Notice::CableLoop);
            return;
        }
        let (result, _) = self.start_with_asio_recycle(config, candidate_id, true, true);
        let result = result.map(|_| ());
        if result.is_ok() {
            self.active_trial = None;
        }
        self.started(result, Some(input), Some(output));
    }

    /// 動いている接続を、選び直した機器・周波数・バッファで始め直す。始まらなければ元の接続へ戻す。
    fn restart_with(&mut self, start: StartWith) {
        if self.active_trial.is_some() {
            self.fail(
                "restart",
                anyhow::anyhow!(
                    "バッファ試行中は接続を変更できません。先に確定するか元に戻してください"
                ),
            );
            if let Some(current) = self.running_config() {
                let (input, output) = names(&current);
                self.started_with_persistence(Ok(()), input, output, false);
            }
            return;
        }
        let Some(original) = self.running_config() else {
            return self.not_running();
        };
        let (config, candidate_id, input, output) = prepare(start);
        if loops(&config) {
            // 元の接続は止めずに、画面の始め直し中だけを戻す。
            let _ = self.notices.send(Notice::CableLoop);
            let (input, output) = names(&original);
            return self.started(Ok(()), input, output);
        }
        self.switch(
            original,
            (config, candidate_id),
            "restart",
            (Some(input), Some(output)),
        );
    }

    /// 動いている接続の設定。止まっていれば `None`。
    fn running_config(&self) -> Option<ActiveAudioConfig> {
        let state = self.host.get_state();
        state.config.filter(|_| state.is_running)
    }

    fn cancel_pass_through(&mut self) {
        if self.host.get_state().is_running && !self.child_gone() {
            if let Err(e) = self.host.cancel_pass_through_test() {
                log::warn!("通過確認テストを解除できません: {e}");
            }
        }
    }

    /// 画面は開始中で結果を待っているので、断るときも開始の失敗として返す。
    fn not_running(&mut self) {
        self.started(Err(anyhow::anyhow!("音声が動いていません")), None, None)
    }

    /// 止めて `config` で始め直す。始まらなければ `original` へ戻し、失敗は `command` として知らせる。
    /// `names` は `config` の入力と出力の名前（戻したときは `original` の名前を知らせる）。
    fn switch(
        &mut self,
        original: ActiveAudioConfig,
        (config, candidate_id): (ActiveAudioConfig, Option<String>),
        command: &'static str,
        names: (Option<String>, Option<String>),
    ) {
        // 止められなければ元の接続のまま動いているので、始め直さずにそのことだけ知らせる。
        if let Err(e) = self.halt() {
            self.fail(command, anyhow::anyhow!(e));
            let (input, output) = self::names(&original);
            return self.started(Ok(()), input, output);
        }
        let _ = self.notices.send(Notice::Stopped);
        let (new_res, recycled_once) =
            self.start_with_asio_recycle(config, candidate_id, true, true);
        let (result, (input, output)) = match new_res {
            Ok(_) => (Ok(()), names),
            Err(e) => {
                let names = self::names(&original);
                // 同じ命令内で既に再生成済みなら、元設定への復帰では再生成を重ねない。
                let (back_res, _) =
                    self.start_with_asio_recycle(original, None, true, !recycled_once);
                match back_res {
                    Ok(_) => {
                        self.fail(command, e);
                        (Ok(()), names)
                    }
                    Err(back) => {
                        log::warn!("元の接続でも始め直せません: {back}");
                        (Err(e), names)
                    }
                }
            }
        };
        self.active_trial = None;
        self.started(result, input, output);
    }

    /// 音切れ改善のための非永続バッファ試行開始（`last_audio_config.json`・履歴を書き換えない）。
    fn start_buffer_trial(&mut self, trial_id: u64, requested_buffer: u32) {
        let result = self
            .try_buffer(trial_id, requested_buffer)
            .map_err(|message| self.trial_failure(trial_id, message));
        let _ = self
            .notices
            .send(Notice::BufferTrialStarted { trial_id, result });
    }

    /// 失敗の応答に、今も動いているか・もう一度戻せるかを添える。
    fn trial_failure(&self, trial_id: u64, message: String) -> TrialFailure {
        TrialFailure {
            message,
            running: self.playing && !self.child_gone(),
            restorable: self
                .active_trial
                .as_ref()
                .is_some_and(|trial| trial.trial_id == trial_id),
        }
    }

    fn try_buffer(
        &mut self,
        trial_id: u64,
        requested_buffer: u32,
    ) -> Result<TrialStartOutcome, String> {
        if self.purpose != Purpose::Music {
            return Err("音楽鑑賞モードでのみ利用できます".to_string());
        }
        if self.active_trial.is_some() || self.host.mode_vst_pending() {
            return Err("別の切替または試行が進行中です".to_string());
        }
        let Some(original) = self.running_config() else {
            return Err("音声が動いていません".to_string());
        };
        // 止められなければ元のまま動いているので、応答だけを返す。
        self.halt()?;
        let _ = self.notices.send(Notice::Stopped);

        // 停止中に押された緊急ミュートを再開直前に必ず反映する（H6）。
        self.apply_urgent_mute();

        let is_asio = original.host.eq_ignore_ascii_case("asio");
        let mut trial_cfg = original.clone();
        trial_cfg.buffer_size = Some(requested_buffer);
        let (input, output) = self::names(&trial_cfg);

        let (trial_res, recycled_once) = self.start_with_asio_recycle(trial_cfg, None, false, true);
        match trial_res {
            Ok(started) if started.buffer_size != requested_buffer => {
                // 要求値が反映されなかった（ASIO 固定バッファ / WASAPI 代替設定）。
                // 直ちに元構成を非永続で復元し、UI とエンジンの試行状態を一致させる（H3）。
                let actual = started.buffer_size;
                if let Err(stop_err) = self.halt() {
                    self.active_trial = Some(ActiveTrial { trial_id, original });
                    self.started_with_persistence(Ok(()), input, output, false);
                    return Err(stop_err);
                }
                let _ = self.notices.send(Notice::Stopped);
                self.restore_original(trial_id, original, !recycled_once)?;
                Ok(TrialStartOutcome::DriverFixed {
                    requested: requested_buffer,
                    actual,
                    is_asio,
                })
            }
            Ok(started) => {
                self.active_trial = Some(ActiveTrial { trial_id, original });
                self.started_with_persistence(Ok(()), input, output, false);
                Ok(TrialStartOutcome::Started {
                    actual_buffer: started.buffer_size,
                })
            }
            Err(err) => {
                let err = format!("{err:#}");
                log::warn!("バッファ試行を開始できません: {err}");
                self.restore_original(trial_id, original, !recycled_once)?;
                Err(err)
            }
        }
    }

    /// 止まっている状態から、試行前の完全な構成へ非永続で戻す（保存設定を汚さない）。
    /// 戻せなければ試行を持ったままにして、停止したことと理由を知らせる（C1/H4）。
    fn restore_original(
        &mut self,
        trial_id: u64,
        original: ActiveAudioConfig,
        allow_recycle: bool,
    ) -> Result<(), String> {
        // 再開直前にも緊急ミュートを必ず反映する（H6）。
        self.apply_urgent_mute();
        let (input, output) = self::names(&original);
        let (restored, _) =
            self.start_with_asio_recycle(original.clone(), None, false, allow_recycle);
        match restored {
            Ok(_) => {
                self.active_trial = None;
                self.started_with_persistence(Ok(()), input, output, false);
                Ok(())
            }
            Err(e) => {
                let message = format!("{e:#}");
                self.active_trial = Some(ActiveTrial { trial_id, original });
                let _ = self.notices.send(Notice::NotStarted(message.clone()));
                Err(message)
            }
        }
    }

    /// 非永続バッファ試行中の現在設定を初めて永続化する（「このまま使う」）。
    fn commit_buffer_trial(&mut self, trial_id: u64) {
        if self.purpose != Purpose::Music {
            let _ = self.notices.send(Notice::BufferTrialCommitted {
                trial_id,
                result: Err("音楽鑑賞モードでのみ確定保存できます".to_string()),
            });
            return;
        }
        if !self
            .active_trial
            .as_ref()
            .is_some_and(|t| t.trial_id == trial_id)
        {
            let _ = self.notices.send(Notice::BufferTrialCommitted {
                trial_id,
                result: Err("対象のバッファ試行が見つかりません".to_string()),
            });
            return;
        }
        if self.host.mode_vst_pending() {
            let _ = self.notices.send(Notice::BufferTrialCommitted {
                trial_id,
                result: Err("プリセット切替中は保存できません".to_string()),
            });
            return;
        }
        let Some(active) = self.running_config() else {
            let _ = self.notices.send(Notice::BufferTrialCommitted {
                trial_id,
                result: Err("音声が動いていません".to_string()),
            });
            return;
        };
        if let Err(e) = input::commit_active_config(&self.host) {
            let _ = self.notices.send(Notice::BufferTrialCommitted {
                trial_id,
                result: Err(e.to_string()),
            });
            return;
        }
        if let Err(e) = crate::usage_file::remember(&self.root, &active) {
            let _ = self.notices.send(Notice::BufferTrialCommitted {
                trial_id,
                result: Err(format!(
                    "接続設定は保存しましたが履歴の更新に失敗しました: {e}"
                )),
            });
            return;
        }
        self.active_trial = None;
        let _ = self.notices.send(Notice::BufferTrialCommitted {
            trial_id,
            result: Ok(()),
        });
        self.list_devices();
    }

    /// 非永続バッファ試行を中止して元の完全構成へ戻す（保存設定は触らない）。
    fn rollback_buffer_trial(&mut self, trial_id: u64) {
        let result = self
            .roll_back(trial_id)
            .map_err(|message| self.trial_failure(trial_id, message));
        let _ = self
            .notices
            .send(Notice::BufferTrialRolledBack { trial_id, result });
    }

    fn roll_back(&mut self, trial_id: u64) -> Result<(), String> {
        let Some(original) = self
            .active_trial
            .as_ref()
            .filter(|t| t.trial_id == trial_id)
            .map(|t| t.original.clone())
        else {
            return Err("対象のバッファ試行が見つかりません".to_string());
        };
        if self.running_config().is_some() {
            // 停止失敗時は `active_trial` を保持して再ロールバック可能にし、未確定保存も防ぐ。
            self.halt()?;
            let _ = self.notices.send(Notice::Stopped);
        }
        self.restore_original(trial_id, original, true)
    }

    /// 開始の結果を画面へ送り、始まったら子に並びと音量を送り直す。
    fn started(
        &mut self,
        result: anyhow::Result<()>,
        input: Option<String>,
        output: Option<String>,
    ) {
        self.started_with_persistence(result, input, output, true);
    }

    fn started_with_persistence(
        &mut self,
        result: anyhow::Result<()>,
        input: Option<String>,
        output: Option<String>,
        remember_usage: bool,
    ) {
        // 開始で子が替わると走査の受付票は失効するので、捨てて（成功したら）頼み直す。
        // 同じ子なら、頼み直しても同じ走査を待ち続ける。
        self.scan = None;
        self.playing = result.is_ok();
        if let Err(e) = result {
            let _ = self.notices.send(Notice::NotStarted(format!("{e:#}")));
            return;
        }
        let config = self.host.get_state().config;
        let asio_pair = config.as_ref().and_then(|c| {
            let from_app = matches!(c.input_source, Some(input::Config::ProcessLoopback(_)));
            let pair = c.routing.and_then(|r| r.input_channels);
            connect::running_asio_pair(&c.host, from_app, pair)
        });
        let buffer_size = config.as_ref().and_then(|c| c.buffer_size);
        let sample_rate = config.as_ref().and_then(|c| c.sample_rate);
        let _ = self.notices.send(Notice::Started {
            engine: self.host.engine_generation(),
            input,
            output,
            connection: config.clone().map(saved_of),
            asio_pair,
            buffer_size,
            sample_rate,
        });
        if self.devices_wanted {
            self.list_devices();
        }
        if remember_usage {
            if let Some(config) = config {
                if let Err(e) = crate::usage_file::remember(&self.root, &config) {
                    log::warn!("使い道の接続を残せません: {e}");
                }
            }
        }
        self.recover();
        if self.channel_scan {
            if let Err(e) = self.host.set_channel_scan(true) {
                log::warn!("開始のあとにチャンネルの信号の監視を頼み直せません: {e}");
            }
        }
    }

    /// 動いている接続の入力のペアだけを替えて、止めてから始め直す。始められなければ、元の割り当てで始め直す。
    fn use_input_pair(&mut self, pair: [usize; 2]) {
        if self.active_trial.is_some() {
            self.fail(
                "set_input_channels",
                anyhow::anyhow!(
                    "バッファ試行中は入力チャンネルを変更できません。先に確定するか元に戻してください"
                ),
            );
            if let Some(current) = self.running_config() {
                let (input, output) = names(&current);
                self.started_with_persistence(Ok(()), input, output, false);
            }
            return;
        }
        let Some(original) = self.running_config() else {
            return self.not_running();
        };
        let mut config = original.clone();
        let mut routing = config.routing.unwrap_or(ChannelRouting {
            input_channels: None,
            output_routing: OutputRouting::Legacy,
        });
        routing.input_channels = Some(pair);
        config.routing = Some(routing);
        let names = (config.input.clone(), config.output.clone());
        self.switch(original, (config, None), "set_input_channels", names);
    }

    fn execute(&mut self, command: &Command) {
        if let Command::StartWith(start)
        | Command::StartAllowMissing(Some(start))
        | Command::Restart(start) = command
        {
            if start.purpose != self.purpose {
                let _ = self
                    .notices
                    .send(Notice::ChangeFailed(SwitchFailure::PurposeMismatch));
                return;
            }
        }
        if matches!(
            command,
            Command::Start
                | Command::StartWith(_)
                | Command::StartAllowMissing(_)
                | Command::Recover(_)
        ) {
            let _ = self.notices.send(Notice::Starting);
        }
        if matches!(command, Command::Start | Command::StartWith(_))
            && self.rack.iter().any(|slot| !slot.loaded)
        {
            let start = match command {
                Command::StartWith(start) => Some(Box::new(start.clone())),
                _ => None,
            };
            let _ = self.notices.send(Notice::MissingPlugins(start));
            return;
        }
        if matches!(
            command,
            Command::Start
                | Command::StartWith(_)
                | Command::StartAllowMissing(_)
                | Command::Recover(_)
        ) && !self.protected
        {
            if let Err(e) = self.protect() {
                return self.started(Err(e), None, None);
            }
        }
        let (name, result) = match *command {
            Command::Leave(_) => unreachable!(),
            Command::Start | Command::StartAllowMissing(None) => return self.start_saved(),
            Command::Recover(ref hold) => {
                // 落ちたあとの並びをもう読み直していたら（選ぶ前に別の操作で子が起きた）、先に外す。
                // 前の子に残した枠は、開始のあとの読み直しで外す。
                if let Some(hold) = hold.as_ref().filter(|_| !self.child_gone()) {
                    self.hold_loaded(hold);
                }
                self.hold = hold.clone();
                self.retry_missing = true;
                self.start_saved();
                self.hold = None;
                self.retry_missing = false;
                return;
            }
            Command::StartWith(ref start) | Command::StartAllowMissing(Some(ref start)) => {
                return self.start_with(start.clone())
            }
            Command::ReachTone(ref step, ref reply) => {
                let result = match step {
                    ToneStep::Play(ms) => obs::begin_reach_tone(&mut self.host, *ms),
                    ToneStep::Stop(receipt) => obs::finish_reach_tone(&mut self.host, receipt),
                };
                let _ = reply.send(result);
                return;
            }
            Command::ListDevices => return self.list_devices(),
            Command::RefreshDevices => {
                self.devices_force_refresh = true;
                return self.list_devices();
            }
            Command::ChannelScan(active) => {
                // 表示の手がかりなので、断られても帯の警告にしない（止まっている間は開始のときに頼み直す）。
                // 子がいない・落ちたあとは送らない（送ると子を起こしてしまう。新しい子は監視なしで始まる）。
                self.channel_scan = active;
                if !self.host.get_state().is_running || self.child_gone() {
                    return;
                }
                if let Err(e) = self.host.set_channel_scan(active) {
                    log::warn!("チャンネルの信号の監視を切り替えられません: {e}");
                }
                return;
            }
            Command::StartPassThroughTest {
                test_id,
                duration_secs,
            } => {
                let result = if !self.host.get_state().is_running || self.child_gone() {
                    Err("not_running".to_string())
                } else {
                    self.host
                        .start_pass_through_test(test_id, duration_secs)
                        .map_err(|e| e.to_string())
                };
                let _ = self
                    .notices
                    .send(Notice::PassThroughStarted { test_id, result });
                return;
            }
            Command::CancelPassThroughTest => return self.cancel_pass_through(),
            Command::UseInputPair(pair) => return self.use_input_pair(pair),
            Command::Restart(ref start) => return self.restart_with(start.clone()),
            Command::StartBufferTrial {
                trial_id,
                buffer_size,
            } => return self.start_buffer_trial(trial_id, buffer_size),
            Command::CommitBufferTrial { trial_id } => return self.commit_buffer_trial(trial_id),
            Command::RollbackBufferTrial { trial_id } => {
                return self.rollback_buffer_trial(trial_id)
            }
            Command::Stop => {
                // `Stop` しても `active_trial` は解除しない（直後の `leave` で未確定構成を保存しないため）。
                return self.stop();
            }
            Command::SetMute(active) => {
                let name = if active { MUTE_ON } else { MUTE_OFF };
                (name, self.change_mute(active))
            }
            Command::SetBypass(active) => {
                let result = self.host.set_global_bypass(active);
                if result.is_ok() {
                    self.bypassed = active;
                }
                ("set_global_bypass", result)
            }
            Command::SetInputGain(value) => {
                let result = self.change_input(value);
                return self.volume_changed(Side::Input, result);
            }
            Command::SetOutputGain(value) => {
                let result = self.change_output(value);
                // 通過確認は、音量が届いたエンジンが取り消す。届かなかったら、ここで取り消す。
                if result.is_err() {
                    self.cancel_pass_through();
                }
                return self.volume_changed(Side::Output, result);
            }
            Command::ScanPlugins => return self.scan(),
            Command::RetryPluginScan(ref path) => return self.retry_scan(path),
            Command::AddPlugin(ref candidate) => {
                return self.add(&candidate.path, candidate.class_id.as_deref())
            }
            Command::RemovePlugin(ref id) => return self.remove(id),
            Command::ReloadMissing => return self.reload_missing(),
            Command::Refill => {
                // 頼まれたあとに今の子も落ちていれば、復旧の選び方を待つ。
                if let Some(child) = self.current_child() {
                    self.recover_into(Some(child));
                }
                return;
            }
            Command::MovePlugin { ref id, to } => return self.place(id, to),
            Command::SetPluginEnabled { ref id, enabled } => {
                return self.edit(
                    id,
                    "set_bypass",
                    |host, id| host.set_bypass(id, !enabled),
                    |slot| slot.enabled = enabled,
                )
            }
            Command::SetPluginMuted { ref id, muted } => {
                return self.edit(
                    id,
                    "set_mute",
                    |host, id| host.set_mute(id, muted),
                    |slot| slot.muted = muted,
                )
            }
            Command::SetPluginGain { ref id, gain } => {
                return self.edit(
                    id,
                    "set_gain",
                    |host, id| host.set_gain(id, gain),
                    |slot| slot.gain = gain,
                )
            }
            Command::PreviewPluginGain { ref id, gain } => {
                // 動かしている間に何度も知らせないよう、断られたら記録だけ残す。離したときの `SetPluginGain` が知らせる。
                if let Some((_, id)) = self.live(id) {
                    if let Err(e) = self.host.set_gain(&id, gain) {
                        log::warn!("set_gain: {e}");
                    }
                }
                return;
            }
            Command::OpenEditor(ref id) => return self.open_editor(id),
            Command::ReadSound => return self.read_sound(),
            Command::ReadPeak(limit) => return self.peak(limit, None),
            Command::Measure(ref action) => return self.measure(action),
            Command::ListProfiles => return self.list_profiles(),
            Command::SaveProfile { ref name, with_vst } => {
                return self.save_profile(name, with_vst)
            }
            Command::OverwriteProfile(ref name) => return self.overwrite_profile(name),
            Command::DuplicateProfile(ref name) => return self.duplicate_profile(name),
            Command::RenameProfile { ref from, ref to } => return self.rename_profile(from, to),
            Command::MoveProfile { ref name, up } => return self.move_profile(name, up),
            Command::ApplyProfile { ref name, restore } => {
                return self.apply_profile(name, restore)
            }
            Command::Record => ("start_voice_check", self.host.start_voice_check(MAX_MS)),
            Command::StopRecording => ("stop_voice_check", self.host.stop_voice_check()),
            Command::SaveRecording { source, ref path } => {
                let saved = self.host.export_voice_check(
                    path.to_string_lossy().into_owned(),
                    source.as_str().to_owned(),
                );
                if saved.is_ok() {
                    let _ = self.notices.send(Notice::RecordingSaved);
                }
                ("export_voice_check", saved)
            }
            Command::Listen(ref listen) => return self.listen(listen.clone()),
            Command::LiveOutput(ref draft) => return self.live_output(draft.clone()),
            Command::Mix(ref action) => return self.mix(action.clone()),
            Command::Modes(ref action) => return self.live_modes(action.clone()),
            Command::PostMix(ref action, ref seen) => {
                return self.post_mix(action.clone(), seen.clone())
            }
            Command::ReadPreparation(confirm) => return self.read_preparation(confirm),
            Command::ReadStats => {
                let stats = self.host.get_engine_runtime_stats().ok().map(|s| Stats {
                    loaded: s.active_plugin_count,
                    enabled: s.enabled_plugin_count,
                    pending_unload: s.pending_unload_count,
                    burned: s.burned_library_count,
                    max_jitter_us: s.max_jitter_us,
                    glitches: s.glitch_count,
                    added_delay: diagnostics::added_delay(
                        s.latency_metadata
                            .as_ref()
                            .is_some_and(|l| l.stream_running),
                        s.latency_metadata
                            .as_ref()
                            .and_then(|l| l.stage_breakdown.as_ref())
                            .and_then(|stages| stages.vst_known_subtotal_samples),
                        (s.total_chain_latency_samples, s.total_chain_latency_ms),
                    ),
                    health: s.processing_health.map(|h| Health {
                        recent_late: h.recent_late,
                        recent_underflow: h.recent_underflow,
                        window_secs: h.window_secs,
                    }),
                });
                let mix = self.mix_stats();
                let _ = self.notices.send(Notice::Stats { stats, mix });
                return;
            }
            Command::ClearExclusions => {
                let cleared = scanner::clear_scan_exclusions(&self.root);
                let _ = self.notices.send(Notice::ExclusionsCleared(cleared));
                return;
            }
            Command::DeleteProfile(ref name) => return self.delete_profile(name),
            Command::ExportProfile { ref name, ref path } => {
                return self.export_profile(name, path)
            }
            Command::ImportProfile(ref path) => return self.import_profile(path),
            Command::SetPeak(limit, enabled) => {
                return self.set_peak(limit, |config| PeakConfig { enabled, ..config })
            }
            Command::SetPeakLimits {
                limit,
                ceiling_db,
                release_ms,
            } => {
                return self.set_peak(limit, |config| PeakConfig {
                    ceiling_db,
                    release_ms,
                    ..config
                })
            }
            Command::PreviewPeakLimits {
                limit,
                ceiling_db,
                release_ms,
            } => return self.preview_peak(limit, ceiling_db, release_ms),
            Command::SetSound(change) => return self.set_sound(change),
            Command::PreviewSound(change) => return self.preview_sound(change),
            Command::ToggleNoise => return self.toggle_noise(),
            Command::KeepEditorStates => return self.keep_editor_states(),
            Command::SaveRack(ref done) => {
                // VST の設定の取得は長くなりうるので、音量とミュートを先に残す（終了の待ちは数秒で切れる）。
                self.flush_levels();
                self.save(true);
                // 取得の合間に緊急ミュートが効いていたら、それも残す。
                if self.levels_dirty {
                    self.flush_levels();
                }
                if let Some(done) = done {
                    let _ = done.send(());
                }
                return;
            }
        };
        if let Err(e) = result {
            self.fail(name, e);
        }
    }

    /// 一覧が手元に無ければ子に走査を頼み、結果は `poll_scan` で受け取る（走査中に重ねて頼まない）。
    /// `devices_force_refresh` が立っているときはキャッシュを破棄して強制再走査する。
    fn list_devices(&mut self) {
        self.devices_wanted = true;
        if self.scan.is_some() {
            return;
        }
        let force = std::mem::take(&mut self.devices_force_refresh);
        let started = if force {
            devices::begin_refresh(&mut self.host)
        } else {
            devices::begin(&mut self.host)
        };
        match started {
            Ok(devices::Start::Ready(list)) => self.send_devices(list),
            Ok(devices::Start::Pending(ticket)) => {
                let now = Instant::now();
                self.scan = Some(Scan {
                    ticket,
                    deadline: now + SCAN_LIMIT,
                    next_poll: now + SCAN_POLL,
                });
            }
            Err(e) => self.devices_failed(e),
        }
    }

    /// 一覧を読めなかった。画面が確認中のまま待たないように知らせる。
    fn devices_failed(&mut self, error: anyhow::Error) {
        self.devices_wanted = false;
        self.fail("enumerate_devices", error);
        let _ = self.notices.send(Notice::DevicesFailed);
    }

    fn poll_scan(&mut self) {
        let now = Instant::now();
        let Some(mut scan) = self.scan.take_if(|scan| now >= scan.next_poll) else {
            return;
        };
        let error = match devices::poll(&mut self.host, &scan.ticket) {
            Ok(Some(list)) => return self.send_devices(list),
            Ok(None) if now < scan.deadline => {
                scan.next_poll = now + SCAN_POLL;
                self.scan = Some(scan);
                return;
            }
            Ok(None) => {
                anyhow::anyhow!("デバイス検出が時間切れになりました。再試行してください。")
            }
            Err(e) => e,
        };
        if let Err(cancel) = devices::cancel(&mut self.host, &scan.ticket) {
            log::warn!("機器の走査を取り消せません: {cancel}");
        }
        // 子が落ちて途切れたなら、復旧の案内に任せ、次に始まったときに頼み直す。
        // 画面が「確認しています」のまま止まらないよう、未取得の通知だけは送る。
        if self.child_gone() {
            log::warn!("子が落ちて機器の走査が途切れました: {error}");
            let _ = self.notices.send(Notice::DevicesFailed);
            return;
        }
        self.devices_failed(error);
    }

    fn send_devices(&mut self, list: vst_host_lib::audio::AudioDeviceList) {
        self.devices_wanted = false;
        let devices = list
            .inputs
            .into_iter()
            .chain(list.outputs)
            .map(|d| Device {
                host: connect::canonical_host(&d.host),
                name: d.name,
                label: d.label,
                id: d.id,
                is_input: d.is_input,
                is_default: d.is_default,
                channels: d.channels,
                rates: d.sample_rate_ranges,
                buffers: d.buffer_size_range,
            })
            .collect();
        let saved = self
            .host
            .read_saved_audio_config()
            .ok()
            .flatten()
            .map(saved_of);
        let remembered = crate::usage_file::load(&self.root)
            .into_iter()
            .map(saved_of)
            .collect();
        let _ = self.notices.send(Notice::Devices {
            devices,
            saved,
            remembered,
        });
    }

    /// 停止の結果は通知（`audio-stopped`）を待たずに送る。止まったことの通知が重なっても、画面の状態は同じになる。
    fn stop(&mut self) {
        let notice = match self.halt() {
            Ok(()) => Notice::Stopped,
            Err(e) => Notice::StopFailed(e),
        };
        let _ = self.notices.send(notice);
    }

    /// 止める。知らせは呼ぶ側が送る。
    fn halt(&mut self) -> Result<(), String> {
        // VST の窓を開いたまま止めても、それまでの調整を残す。
        self.save(true);
        let result = self.host.stop().map_err(|e| e.to_string());
        self.playing &= result.is_err();
        // 止めるときに子を終わらせていれば、走査は失効している。同じ子なら同じ走査を待ち続ける。
        if self.scan.take().is_some() {
            self.list_devices();
        }
        result
    }

    fn fail(&self, command: &'static str, error: anyhow::Error) {
        let _ = self.notices.send(Notice::Failed {
            command,
            message: error.to_string(),
        });
    }
}

/// ASIO 再生成の可否判定に必要な状態。
#[derive(Clone, Copy, Debug)]
struct AsioRecycleContext<'a> {
    purpose: Purpose,
    host: &'a str,
    had_existing_engine: bool,
    asio_used_in_child: bool,
    armed: bool,
    mode_vst_pending: bool,
    child_exited: bool,
}

/// ASIO の開始が既存の子プロセスで失敗したときに、子プロセスを作り直して 1 回だけ再試行してよいか判定する。
/// 操作ロック中（`armed`）・配信通話モード・初回子プロセス（ASIO 未使用）・切替中・子クラッシュ時は対象外。
fn should_recycle_asio_engine(ctx: AsioRecycleContext<'_>) -> bool {
    ctx.purpose == Purpose::Music
        && ctx.host.eq_ignore_ascii_case("asio")
        && ctx.had_existing_engine
        && ctx.asio_used_in_child
        && !ctx.armed
        && !ctx.mode_vst_pending
        && !ctx.child_exited
}

/// エンジン側の ASIO ドライバー／ストリーム構築・開始エラーかどうかを判別する。
/// ホスト側の操作ロック・機器 ID 照合・アプリ入力・循環拒否などの意図的な拒否では再生成しない。
fn is_asio_driver_start_error(err: &anyhow::Error) -> bool {
    let text = format!("{err:#}");
    let host_rejection_markers = [
        "操作ロック",
        "本番保護",
        "IDを確認できません",
        "識別情報が不正",
        "接続設定の確認に対応していません",
        "アプリ入力",
        "原音用と本人用の出力先を分けてください",
        "別の切替または試行が進行中",
        "音声が動いていません",
    ];
    if host_rejection_markers.iter().any(|m| text.contains(m)) {
        return false;
    }
    let engine_start_markers = [
        "Stream Build Failed",
        "Input Stream Build Failed",
        "play() failed",
        "ASIO",
        "DeviceNotAvailable",
        "StreamConfigNotSupported",
        "InvalidArgument",
        "BackendSpecific",
        "デバイスが見つかりません",
        "指定された設定",
        "バックエンドエラー",
        "Input device not found",
        "Output device not found",
        "Failed to init host",
    ];
    engine_start_markers.iter().any(|m| text.contains(m))
}

/// 開始を試し、失敗時に `can_recycle` が真のときだけ 1 回再生成してから再試行する。
fn run_with_single_asio_recycle<S, T>(
    state: &mut S,
    can_recycle: impl FnOnce(&S, &anyhow::Error) -> bool,
    mut attempt: impl FnMut(&mut S) -> anyhow::Result<T>,
    recycle: impl FnOnce(&mut S, &anyhow::Error) -> anyhow::Result<()>,
) -> anyhow::Result<T> {
    match attempt(state) {
        Ok(value) => Ok(value),
        Err(first_err) if can_recycle(state, &first_err) => {
            recycle(state, &first_err)?;
            attempt(state)
        }
        Err(first_err) => Err(first_err),
    }
}

/// 選んだ機器から、開始する設定・アプリの候補・画面に出す入力と出力の名前を作る。
pub fn draft(start: StartWith) -> Saved {
    saved_of(prepare(start).0)
}

fn prepare(start: StartWith) -> (ActiveAudioConfig, Option<String>, String, String) {
    let (input, input_name, source, candidate_id) = match start.input {
        Input::Device(device) => {
            let purpose = start.purpose;
            let name = shown(&device);
            let source = input::Config::Device {
                purpose: host_purpose(purpose),
            };
            (Some(device), name, source, None)
        }
        Input::App {
            candidate_id,
            source,
        } => {
            let name = source.name.clone();
            let source = input::Config::ProcessLoopback(input::ProcessConfig {
                app_key: source.key,
                app_name: source.name,
                raw_endpoint_id: source.route,
                purpose: host_purpose(start.purpose),
            });
            (None, name, source, Some(candidate_id))
        }
    };
    let config = ActiveAudioConfig {
        input_source: Some(source),
        host: start.output.host.clone(),
        input: input.as_ref().map(|d| d.name.clone()),
        output: Some(start.output.name.clone()),
        input_id: input.and_then(|d| d.id),
        output_id: start.output.id.clone(),
        buffer_size: start.buffer_size,
        sample_rate: start.sample_rate,
        routing: Some(channel_routing(start.routing)),
    };
    let output_name = shown(&start.output);
    (config, candidate_id, input_name, output_name)
}

/// 画面に出す機器の名前（正式な名前があればそれ）。
fn shown(device: &Device) -> String {
    device.label.clone().unwrap_or_else(|| device.name.clone())
}

/// 音楽の WASAPI の機器入力で、再生元と出力先が同じ仮想ケーブルか（始めると音が回り続ける）。
fn loops(config: &ActiveAudioConfig) -> bool {
    matches!(
        config.input_source,
        Some(input::Config::Device {
            purpose: input::Purpose::Music
        })
    ) && config.host.eq_ignore_ascii_case("WASAPI")
        && config
            .input
            .as_deref()
            .zip(config.output.as_deref())
            .is_some_and(|(input, output)| cable_loops(input, output))
}

/// アプリの音声で動く設定なら、そのアプリの名前。
fn app_name(config: &ActiveAudioConfig) -> Option<String> {
    match &config.input_source {
        Some(input::Config::ProcessLoopback(app)) => Some(app.app_name.clone()),
        _ => None,
    }
}

/// 帯に出す入力（アプリの音声ならアプリの名前）と出力の名前。
fn names(config: &ActiveAudioConfig) -> (Option<String>, Option<String>) {
    (
        app_name(config).or(config.input.clone()),
        config.output.clone(),
    )
}

fn host_purpose(purpose: Purpose) -> input::Purpose {
    match purpose {
        Purpose::Voice => input::Purpose::Voice,
        Purpose::Music => input::Purpose::Music,
    }
}

/// 保存した接続のうち、機器を選ぶのに使う部分。
fn saved_of(c: ActiveAudioConfig) -> Saved {
    let purpose = ui_purpose(crate::usage_file::purpose_of(&c));
    Saved {
        host: connect::canonical_host(&c.host),
        input: c.input,
        input_id: c.input_id,
        output: c.output,
        output_id: c.output_id,
        sample_rate: c.sample_rate,
        buffer_size: c.buffer_size,
        routing: c.routing.map(|r| Routing {
            input: r.input_channels,
            output: match r.output_routing {
                OutputRouting::Legacy => Output::Legacy,
                OutputRouting::Independent { channels } => Output::Independent(channels),
                OutputRouting::Insert => Output::Insert,
            },
        }),
        purpose,
        app: match c.input_source {
            Some(input::Config::ProcessLoopback(app)) => Some(AppSource {
                key: app.app_key,
                name: app.app_name,
                route: app.raw_endpoint_id,
            }),
            _ => None,
        },
    }
}

fn ui_purpose(purpose: input::Purpose) -> Purpose {
    match purpose {
        input::Purpose::Voice => Purpose::Voice,
        input::Purpose::Music => Purpose::Music,
    }
}

/// 画面が選んだ割り当てを、ホストの形にする。
fn channel_routing(routing: Routing) -> ChannelRouting {
    ChannelRouting {
        input_channels: routing.input,
        output_routing: match routing.output {
            Output::Legacy => OutputRouting::Legacy,
            Output::Independent(channels) => OutputRouting::Independent { channels },
            Output::Insert => OutputRouting::Insert,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mute_runs_first_and_superseded_gains_are_skipped() {
        let pending = [
            Command::SetOutputGain(0.5),
            Command::SetInputGain(0.8),
            Command::SetOutputGain(0.2),
            Command::SetMute(true),
        ];
        let order: Vec<String> = order(&pending).iter().map(|c| format!("{c:?}")).collect();
        assert_eq!(
            order,
            ["SetMute(true)", "SetInputGain(0.8)", "SetOutputGain(0.2)"]
        );
    }

    #[test]
    fn later_gain_supersedes_earlier_gain_of_same_kind_only() {
        assert!(Command::SetInputGain(0.5).supersedes(&Command::SetInputGain(0.2)));
        assert!(!Command::SetOutputGain(0.5).supersedes(&Command::SetInputGain(0.2)));
        assert!(!Command::SetMute(true).supersedes(&Command::SetMute(false)));
        let gain = |id: &str| Command::SetPluginGain {
            id: id.into(),
            gain: 1.0,
        };
        assert!(gain("a").supersedes(&gain("a")));
        assert!(!gain("a").supersedes(&gain("b")));
        let limits = |ceiling_db| Command::SetPeakLimits {
            limit: Limit::Sample,
            ceiling_db,
            release_ms: 100.0,
        };
        assert!(limits(-1.0).supersedes(&limits(-2.0)));
        let true_peak = Command::SetPeakLimits {
            limit: Limit::TruePeak,
            ceiling_db: -1.0,
            release_ms: 100.0,
        };
        assert!(!true_peak.supersedes(&limits(-2.0)));
        let preview = |id: &str| Command::PreviewPluginGain {
            id: id.into(),
            gain: 1.0,
        };
        assert!(preview("a").supersedes(&preview("a")));
        assert!(gain("a").supersedes(&preview("a")));
        assert!(!preview("a").supersedes(&gain("a")));
        assert!(!preview("a").supersedes(&preview("b")));
        let preview_limits = |limit| Command::PreviewPeakLimits {
            limit,
            ceiling_db: -1.0,
            release_ms: 100.0,
        };
        assert!(limits(-1.0).supersedes(&preview_limits(Limit::Sample)));
        assert!(!preview_limits(Limit::Sample).supersedes(&limits(-2.0)));
        assert!(!preview_limits(Limit::TruePeak).supersedes(&preview_limits(Limit::Sample)));
        let scene = Command::Modes(ModeAction::Scene("B".into()));
        assert!(scene.supersedes(&Command::Modes(ModeAction::Scene("A".into()))));
        assert!(!scene.supersedes(&Command::ApplyProfile {
            name: "A".into(),
            restore: false
        }));
    }

    #[test]
    fn only_music_on_a_wasapi_device_input_is_refused_as_a_cable_loop() {
        let config = |host: &str, purpose, output: &str| ActiveAudioConfig {
            host: host.into(),
            input_source: Some(input::Config::Device { purpose }),
            input: Some("CABLE Output".into()),
            output: Some(output.into()),
            ..ActiveAudioConfig::default()
        };
        let music = input::Purpose::Music;
        assert!(loops(&config("WASAPI", music, "CABLE Input")));
        assert!(!loops(&config("WASAPI", music, "Speakers")));
        assert!(!loops(&config(
            "WASAPI",
            input::Purpose::Voice,
            "CABLE Input"
        )));
        assert!(!loops(&config("ASIO", music, "CABLE Input")));
    }

    #[test]
    fn names_use_the_app_name_for_app_audio() {
        let mut config = ActiveAudioConfig {
            input_source: None,
            host: "WASAPI".into(),
            input: Some("Mic".into()),
            output: Some("Speakers".into()),
            input_id: None,
            output_id: None,
            buffer_size: None,
            sample_rate: None,
            routing: None,
        };
        assert_eq!(
            names(&config),
            (Some("Mic".into()), Some("Speakers".into()))
        );
        config.input = None;
        config.input_source = Some(input::Config::ProcessLoopback(input::ProcessConfig {
            app_key: "key".into(),
            app_name: "Player".into(),
            raw_endpoint_id: "route".into(),
            purpose: input::Purpose::Music,
        }));
        assert_eq!(
            names(&config),
            (Some("Player".into()), Some("Speakers".into()))
        );
    }

    #[test]
    fn later_preview_supersedes_only_the_same_slider_and_never_the_saving_change() {
        let preview = |change| Command::PreviewSound(change);
        assert!(preview(Change::Amount(0.6)).supersedes(&preview(Change::Amount(0.5))));
        assert!(!preview(Change::Amount(0.6)).supersedes(&preview(Change::Strength(0.5))));
        assert!(!preview(Change::Amount(0.6)).supersedes(&Command::SetSound(Change::Amount(0.5))));
        assert!(!Command::SetSound(Change::Amount(0.6)).supersedes(&preview(Change::Amount(0.5))));
    }

    /// 配信ミックスの音量を動かしている間に溜まった命令：同じつまみの前の試しだけを飛ばし、離したときの確定は残す。
    #[test]
    fn mix_previews_collapse_per_slider_and_never_drop_the_saving_change() {
        use auralyn_ui_model::mix::Change::{MusicGain, VoiceGain};
        let preview = |change| Command::Mix(MixAction::Preview(change));
        let commit = |change| Command::Mix(MixAction::Levels(change));
        let pending = [
            preview(VoiceGain(0.5)),
            preview(MusicGain(0.4)),
            preview(VoiceGain(0.6)),
            commit(VoiceGain(0.7)),
            preview(VoiceGain(0.8)),
        ];
        let order: Vec<String> = order(&pending).iter().map(|c| format!("{c:?}")).collect();
        assert_eq!(
            order,
            [
                "Mix(Preview(MusicGain(0.4)))",
                "Mix(Levels(VoiceGain(0.7)))",
                "Mix(Preview(VoiceGain(0.8)))"
            ]
        );
    }

    /// 配信音を仕上げる VST の音量も同じ：VST ごとに前の試しだけを飛ばし、確定（版を進める `Gain`）は残す。
    #[test]
    fn post_mix_gain_previews_collapse_per_plugin_and_never_drop_the_committing_gain() {
        let preview = |id: &str, gain| {
            Command::PostMix(
                PostAction::PreviewGain {
                    id: id.into(),
                    gain,
                },
                None,
            )
        };
        let commit = |id: &str, gain| {
            Command::PostMix(
                PostAction::Gain {
                    id: id.into(),
                    gain,
                },
                None,
            )
        };
        let pending = [
            preview("a", 0.5),
            preview("b", 0.4),
            preview("a", 0.6),
            commit("a", 0.7),
            preview("a", 0.8),
        ];
        let order: Vec<String> = order(&pending).iter().map(|c| format!("{c:?}")).collect();
        assert_eq!(
            order,
            [
                r#"PostMix(PreviewGain { id: "b", gain: 0.4 }, None)"#,
                r#"PostMix(Gain { id: "a", gain: 0.7 }, None)"#,
                r#"PostMix(PreviewGain { id: "a", gain: 0.8 }, None)"#
            ]
        );
    }

    #[test]
    fn saved_request_keeps_mute_and_gain() {
        let slot = Slot {
            id: "a".into(),
            name: "Comp".into(),
            enabled: true,
            muted: true,
            gain: 0.5,
            loaded: true,
            child: 0,
            path: "C:/VST3/Comp.vst3".into(),
            class_id: None,
            state: None,
        };
        let request = slot.request();
        assert!(request.muted);
        assert_eq!(request.gain, 0.5);
    }

    /// 試験ごとの設定のフォルダ。
    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "auralyn-engine-{}-{stamp}-{name}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn text(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.0.join(name)).ok()
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 子を起こさない制御。`blocked` は前回の VST の切り替えが途中の状態で、ホストは安全のためにミュートし、子を起こさない。
    fn control(root: &Root, blocked: bool) -> (Control, flume::Receiver<Notice>) {
        let workspace = Workspace::load(&root.0, Purpose::Voice).unwrap();
        crate::workspace::remember(&root.0, Purpose::Voice).unwrap();
        if blocked {
            std::fs::write(workspace.dir.join("live-mode-vst-journal.json"), "{}").unwrap();
        }
        let (notices, received) = flume::unbounded();
        let host = AudioHost::new(workspace.dir.clone());
        let control = Control::new(
            host,
            root.0.clone(),
            &workspace,
            notices,
            Arc::default(),
            Arc::default(),
        );
        (control, received)
    }

    fn plugin(state: &str) -> Slot {
        Slot {
            id: "a".into(),
            name: "Comp".into(),
            enabled: true,
            muted: false,
            gain: 1.0,
            loaded: true,
            child: 0,
            path: "C:/VST3/Comp.vst3".into(),
            class_id: None,
            state: Some(state.into()),
        }
    }

    /// 届いた並びの枠の数。並びが届いていなければ `None`。
    fn rack_notice(received: &flume::Receiver<Notice>) -> Option<usize> {
        received.drain().find_map(|notice| match notice {
            Notice::Rack(rack) => Some(rack.len()),
            _ => None,
        })
    }

    /// 並びが届くまで画面は「読み込み中」と出すので、読む物が無いときも空の並びを届ける。
    #[test]
    fn the_rack_is_sent_even_without_a_readable_save() {
        let root = Root::new("rack-sent");
        let (mut control, received) = control(&root, false);
        control.restore_saved();
        assert_eq!(rack_notice(&received), Some(0), "保存が無い");

        // フォルダーなら、あるのに読めない。
        std::fs::create_dir(control.config_dir.join(RACK_FILE)).unwrap();
        control.restore_saved();
        assert_eq!(rack_notice(&received), Some(0), "保存を読めない");
        assert!(control.read_only);
    }

    fn muted_notice(received: &flume::Receiver<Notice>) -> bool {
        received
            .try_iter()
            .any(|notice| matches!(notice, Notice::Muted(true)))
    }

    const POINTER: &str = "gpui_workspace.json";
    const MIGRATION: &str = "gpui_workspace_migration.json";
    const VOICE: &str = "workspaces/voice";
    const MUSIC: &str = "workspaces/music";

    fn pointer_is(root: &Root, purpose: Purpose) -> bool {
        crate::workspace::initial(&root.0).unwrap() == Some(purpose)
    }

    #[test]
    fn a_broken_preset_order_stops_loading_and_is_kept() {
        let root = Root::new("presets");
        let name = format!("{VOICE}/gpui_presets.json");
        for broken in ["{", r#"{"version":2,"order":[]}"#] {
            root.write(&name, broken);
            assert!(
                Workspace::load(&root.0, Purpose::Voice).is_err(),
                "{broken}"
            );
            assert_eq!(root.text(&name).as_deref(), Some(broken));
        }
    }

    #[test]
    fn quarantine_moves_only_broken_files_and_lets_the_workspace_open() {
        let root = Root::new("quarantine");
        assert!(Workspace::quarantine_broken(&root.0, Some(Purpose::Voice))
            .unwrap()
            .is_empty());
        let broken = [
            POINTER.to_owned(),
            MIGRATION.to_owned(),
            format!("{VOICE}/gpui_levels.json"),
            format!("{VOICE}/gpui_rack.json"),
            format!("{VOICE}/gpui_sound.json"),
            format!("{VOICE}/last_audio_config.json"),
            format!("{VOICE}/gpui_presets.json"),
        ];
        for name in &broken {
            root.write(name, "{");
        }
        // ほかの使い道の保存は、壊れていても触らない。
        let other = format!("{MUSIC}/gpui_rack.json");
        root.write(&other, "{");
        let kept = format!("{VOICE}/mixing.json");
        root.write(&kept, "mix");

        let moved = Workspace::quarantine_broken(&root.0, Some(Purpose::Voice)).unwrap();
        assert_eq!(moved.len(), broken.len());
        for name in &broken {
            assert_eq!(root.text(name), None, "{name}");
            assert_eq!(root.text(&format!("{name}.bad")).as_deref(), Some("{"));
        }
        assert_eq!(root.text(&other).as_deref(), Some("{"));
        assert_eq!(root.text(&kept).as_deref(), Some("mix"));
        Workspace::load(&root.0, Purpose::Voice).unwrap();
        crate::workspace::remember(&root.0, Purpose::Voice).unwrap();
        assert!(Workspace::quarantine_broken(&root.0, Some(Purpose::Voice))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn quarantine_keeps_valid_files_and_skips_the_voice_sound_for_music() {
        let root = Root::new("valid");
        let workspace = Workspace::load(&root.0, Purpose::Music).unwrap();
        workspace.levels.save(&workspace.dir).unwrap();
        root.write(&format!("{MUSIC}/gpui_rack.json"), "[]");
        root.write(
            &format!("{MUSIC}/gpui_presets.json"),
            r#"{"version":1,"order":[]}"#,
        );
        root.write(&format!("{MUSIC}/gpui_sound.json"), "{");
        assert!(Workspace::quarantine_broken(&root.0, Some(Purpose::Music))
            .unwrap()
            .is_empty());
        Workspace::load(&root.0, Purpose::Music).unwrap();
    }

    /// 保存に失敗したら切り替えず、最後に使った使い道も相手のミュートも変えない。
    #[test]
    fn a_failed_save_keeps_the_current_side() {
        for blocker in ["gpui_rack.json.tmp", "gpui_levels.json.tmp"] {
            let root = Root::new(blocker);
            let (mut control, _received) = control(&root, false);
            control.levels.muted = true;
            std::fs::create_dir(control.config_dir.join(blocker)).unwrap();
            assert!(
                matches!(control.leave(Purpose::Music), Err(SwitchFailure::Detail(_))),
                "{blocker}"
            );
            assert!(pointer_is(&root, Purpose::Voice), "{blocker}");
            assert_eq!(root.text(&format!("{MUSIC}/gpui_levels.json")), None);
        }
    }

    #[test]
    fn a_broken_target_keeps_the_current_side() {
        for file in ["gpui_presets.json", "gpui_rack.json"] {
            let root = Root::new(file);
            let target = format!("{MUSIC}/{file}");
            root.write(&target, "{");
            let (mut control, _received) = control(&root, false);
            assert!(control.leave(Purpose::Music).is_err(), "{file}");
            assert!(pointer_is(&root, Purpose::Voice), "{file}");
            assert_eq!(root.text(&target).as_deref(), Some("{"));
            assert_eq!(root.text(&format!("{VOICE}/gpui_levels.json")), None);
        }
    }

    /// 子が落ちていれば聞かずに、最後に保存した VST の中の設定のまま切り替える。
    #[test]
    fn switching_after_the_engine_died_keeps_the_saved_plugin_state() {
        let root = Root::new("exited");
        let (mut control, _received) = control(&root, false);
        control.rack = vec![plugin("kept")];
        // 子がいれば聞くので、答えが無ければ切り替えない。
        assert!(control.leave(Purpose::Music).is_err());
        control.exited.store(true, Ordering::SeqCst);
        assert_eq!(
            control.leave(Purpose::Music).unwrap().purpose,
            Purpose::Music
        );
        assert!(pointer_is(&root, Purpose::Music));
        let saved: Vec<RestorePluginRequest> =
            serde_json::from_str(&root.text(&format!("{VOICE}/gpui_rack.json")).unwrap()).unwrap();
        assert_eq!(saved[0].state.as_deref(), Some("kept"));
    }

    /// 読めなかった並びは上書きせず、切り替えは妨げない。
    #[test]
    fn an_unreadable_rack_neither_blocks_switching_nor_is_overwritten() {
        let root = Root::new("read-only");
        let (mut control, _received) = control(&root, false);
        let name = format!("{VOICE}/gpui_rack.json");
        root.write(&name, "{");
        control.read_only = true;
        control.leave(Purpose::Music).unwrap();
        assert_eq!(root.text(&name).as_deref(), Some("{"));
        assert!(pointer_is(&root, Purpose::Music));
    }

    #[test]
    fn an_urgent_mute_during_a_switch_mutes_both_sides() {
        let root = Root::new("urgent");
        let (mut control, received) = control(&root, false);
        // 子を起こさないように、落ちた扱いにする。
        control.exited.store(true, Ordering::SeqCst);
        control.urgent_mute.store(true, Ordering::SeqCst);
        let next = control.leave(Purpose::Music).unwrap();
        assert!(control.levels.muted && next.levels.muted);
        assert!(Levels::load(&control.config_dir).unwrap().muted);
        assert!(Levels::load(&next.dir).unwrap().muted);
        assert!(muted_notice(&received));
    }

    #[test]
    fn a_later_unmute_withdraws_a_pending_urgent_mute() {
        let (commands, received) = flume::unbounded();
        let (_, notices) = flume::unbounded();
        let engine = Engine {
            workspace: Workspace {
                purpose: Purpose::Voice,
                dir: PathBuf::new(),
                levels: Levels::default(),
            },
            commands,
            notices,
            levels: Arc::default(),
            timing: vst_host_lib::obs_timing::conditions(&AudioHost::new(
                std::env::temp_dir().join("auralyn-engine-unused"),
            )),
            urgent_mute: Arc::default(),
        };
        engine.request_urgent_mute();
        assert!(engine.urgent_mute.load(Ordering::SeqCst));
        assert!(matches!(received.try_recv(), Ok(Command::SetMute(true))));
        engine.send(Command::SetMute(false));
        assert!(!engine.urgent_mute.load(Ordering::SeqCst));
    }

    /// エンジン側が安全のためにミュートしていたら、保存した解除の値を送り直さない。
    #[test]
    fn protecting_never_releases_a_host_side_mute() {
        let root = Root::new("protect");
        let (mut control, received) = control(&root, true);
        assert!(control.host.global_muted() && !control.levels.muted);
        // 途中の切り替えがある間は、ミュートのほかは断られる。
        assert!(control.protect().is_err());
        assert!(control.levels.muted && control.levels_dirty);
        assert!(control.host.global_muted());
        assert!(muted_notice(&received));
    }

    #[test]
    fn a_volume_success_is_told_only_after_a_failure_of_the_same_side() {
        let root = Root::new("volume");
        let (mut control, received) = control(&root, false);
        let mut told = |side, ok: bool| {
            let result = if ok {
                Ok(())
            } else {
                Err(anyhow::anyhow!("timeout"))
            };
            control.volume_changed(side, result);
            received
                .try_iter()
                .map(|notice| match notice {
                    Notice::VolumeFailed(side, _) => (side, false),
                    Notice::VolumeApplied(side) => (side, true),
                    _ => panic!("音量のほかの知らせが届いた"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(told(Side::Output, true), []);
        assert_eq!(told(Side::Output, false), [(Side::Output, false)]);
        assert_eq!(told(Side::Input, true), []);
        assert_eq!(told(Side::Output, true), [(Side::Output, true)]);
        assert_eq!(told(Side::Output, true), []);
    }

    /// 下げた音量は次の開始で効くので、案内を消す。上げた音量は元の値で始まるので、残す。
    #[test]
    fn starting_applies_only_a_lowered_output_volume() {
        let root = Root::new("volume-start");
        // 途中の切り替えがある間は、音量の変更は断られる。
        let (mut control, received) = control(&root, true);
        let mut fail_then_start = |value| {
            let result = control.change_output(value);
            assert!(result.is_err());
            control.volume_changed(Side::Output, result);
            received.drain();
            control.output_started();
            received
                .try_iter()
                .any(|notice| matches!(notice, Notice::VolumeApplied(Side::Output)))
        };
        assert!(!fail_then_start(1.5));
        assert!(fail_then_start(0.0));
        control.output_started();
        assert!(received.is_empty());
    }

    #[test]
    fn unsupported_plugin_state_keeps_the_saved_one_and_urgent_mute_applies_between_queries() {
        let root = Root::new("state");
        let (mut control, received) = control(&root, true);
        control.rack = vec![plugin("kept"), plugin("old")];
        let urgent = control.urgent_mute.clone();
        let mut seen = Vec::new();
        control
            .capture_states_with(true, |_, _| {
                seen.push(muted_notice(&received));
                urgent.store(true, Ordering::SeqCst);
                if seen.len() == 1 {
                    anyhow::bail!(
                        "{}: Failed to get state from component: 1",
                        vst_host_lib::vst_host::STATE_NOT_IMPLEMENTED_TAG
                    );
                }
                Ok("new".into())
            })
            .unwrap();
        assert_eq!(seen, [false, true]);
        assert_eq!(control.rack[0].state.as_deref(), Some("kept"));
        assert_eq!(control.rack[1].state.as_deref(), Some("new"));
        // ほかの失敗は、切り替えの前の保存では止める。
        assert!(control
            .capture_states_with(true, |_, _| anyhow::bail!("timeout"))
            .is_err());
    }

    /// エンジンから設定が届いたことにする（命令はまだ処理しない）。
    fn arrive(control: &Control, id: &str, state: &str) {
        let mut states = control.editor_states.lock().unwrap();
        states.insert(id.into(), state.into());
    }

    /// 窓の表示中に届いた設定は、その VST の分だけを保存する。もう無い ID と、読めていない枠には当てない。
    #[test]
    fn a_state_from_an_open_editor_is_saved_for_that_vst_only() {
        let root = Root::new("editor-state");
        let (mut control, _received) = control(&root, false);
        control.rack = vec![
            plugin("old"),
            Slot {
                id: "missing-1".into(),
                loaded: false,
                ..plugin("kept")
            },
        ];
        arrive(&control, "gone", "x");
        arrive(&control, "missing-1", "x");
        control.execute(&Command::KeepEditorStates);
        let file = format!("{VOICE}/gpui_rack.json");
        assert_eq!(root.text(&file), None);

        arrive(&control, "a", "new");
        control.execute(&Command::KeepEditorStates);
        let saved: Vec<RestorePluginRequest> =
            serde_json::from_str(&root.text(&file).unwrap()).unwrap();
        let states: Vec<_> = saved.iter().map(|r| r.state.as_deref()).collect();
        assert_eq!(states, [Some("new"), Some("kept")]);

        // 読めなかった保存は、自動保存でも上書きしない。
        control.read_only = true;
        arrive(&control, "a", "newer");
        control.execute(&Command::KeepEditorStates);
        assert!(!root.text(&file).unwrap().contains("newer"));
    }

    /// 停止や終了で取り直した設定を、その前に届いていた古い設定で上書きしない。
    #[test]
    fn a_state_that_arrived_before_a_fresh_capture_never_overwrites_it() {
        let root = Root::new("editor-stale");
        let (mut control, _received) = control(&root, false);
        control.rack = vec![plugin("old")];
        let states = control.editor_states.clone();
        control
            .capture_states_with(false, |_, _| {
                // 取り直しの応答より先に、子が送っていた知らせが届く。
                states.lock().unwrap().insert("a".into(), "stale".into());
                Ok("fresh".into())
            })
            .unwrap();
        control.execute(&Command::KeepEditorStates);
        assert_eq!(control.rack[0].state.as_deref(), Some("fresh"));

        // 取り直したあと、次の VST を待つ間に届いた設定は新しいので使う。
        control.rack.push(Slot {
            id: "b".into(),
            ..plugin("old-b")
        });
        control
            .capture_states_with(false, |_, id| {
                if id == "b" {
                    states.lock().unwrap().insert("a".into(), "newer".into());
                }
                Ok("fresh".into())
            })
            .unwrap();
        control.execute(&Command::KeepEditorStates);
        assert_eq!(control.rack[0].state.as_deref(), Some("newer"));
        assert_eq!(control.rack[1].state.as_deref(), Some("fresh"));

        // 取り直せなかったときは、届いていた設定を使う。
        arrive(&control, "a", "arrived");
        control
            .capture_states_with(false, |_, _| anyhow::bail!("timeout"))
            .unwrap();
        control.execute(&Command::KeepEditorStates);
        assert_eq!(control.rack[0].state.as_deref(), Some("arrived"));
    }

    /// 子が落ちたあとの読み直しは、落ちる前に届いていた設定から始める。
    #[test]
    fn recovery_starts_from_a_state_that_arrived_before_the_exit() {
        let root = Root::new("editor-recover");
        // 途中の切り替えがある状態にして、子を起こさずに読み直しを失敗させる（枠は設定ごと残る）。
        let (mut control, _received) = control(&root, true);
        control.rack = vec![plugin("old")];
        arrive(&control, "a", "arrived");
        control.exited.store(true, Ordering::SeqCst);
        control.recover();
        assert_eq!(control.rack[0].state.as_deref(), Some("arrived"));
        let saved = root.text(&format!("{VOICE}/gpui_rack.json")).unwrap();
        assert!(
            saved.contains("arrived"),
            "読み直しのあとに本体も落ちても残る"
        );
    }

    /// 落ちたあとに画面が音づくりを読んでも、復旧の方法を選ぶまで並びを読み直さない（#1091）。
    #[test]
    fn reading_the_sound_after_an_exit_does_not_reload_the_rack() {
        let root = Root::new("read-after-exit");
        let (mut control, received) = control(&root, true);
        control.rack = vec![plugin("kept")];
        control.exited.store(true, Ordering::SeqCst);
        control.execute(&Command::ReadSound);
        assert!(control.exited.load(Ordering::SeqCst));
        assert_eq!(control.rack[0].id, "a");
        // まだ一度も読めていないので、送る値も無い。
        assert!(received.try_iter().next().is_none());
    }

    /// もう次の子が動いていれば、その子に読んである枠は読み直さず（二重に鳴らさず）、前の子に残した枠だけを読む（#1102）。
    /// 動いている子の「読めていない」枠（落とした VST・復旧で除いた VST）も、勝手には読まない。
    #[test]
    fn a_refill_reads_only_what_the_running_child_does_not_have() {
        let root = Root::new("refill-partial");
        // 途中の切り替えがある状態にして、子を起こさずに読みを失敗させる（読んだ枠は仮の ID になる）。
        let (mut control, _received) = control(&root, true);
        let slot = |id: &str, loaded: bool, child: u64| Slot {
            id: id.into(),
            loaded,
            child,
            ..plugin(id)
        };
        control.rack = vec![
            slot("stranded", true, 7),
            slot("live", true, 0),
            slot("dropped", false, 7),
        ];
        assert!(control.needs_refill() && !control.child_gone());
        control.execute(&Command::Refill);
        let rack: Vec<_> = control
            .rack
            .iter()
            .map(|slot| (slot.id.as_str(), slot.loaded))
            .collect();
        assert_eq!(
            rack,
            [("missing-1", false), ("live", true), ("dropped", false)]
        );
        assert!(!control.needs_refill());

        // 復旧の「再開」では、除いた VST のほかの「読めていない」枠も読み直す（読めないので仮の ID が変わる）。
        let ids = |control: &Control| {
            let ids = control.rack.iter().map(|slot| slot.id.clone());
            ids.collect::<Vec<_>>()
        };
        control.retry_missing = true;
        control.recover();
        assert_eq!(ids(&control), ["missing-2", "live", "missing-3"]);
        control.hold = Some(Hold::All);
        control.retry_missing = true;
        control.recover();
        assert_eq!(ids(&control), ["missing-2", "live", "missing-3"]);
    }

    /// 前の子の遅れた終了で頼まれた読み直しは、今の子も落ちていれば、復旧の選び方を待つ。
    #[test]
    fn a_refill_waits_for_the_choice_when_the_current_child_is_gone_too() {
        let root = Root::new("refill-gone");
        let (mut control, _received) = control(&root, true);
        control.rack = vec![plugin("kept")];
        control.exited.store(true, Ordering::SeqCst);
        control.execute(&Command::Refill);
        assert_eq!(control.rack[0].id, "a");
        assert!(control.child_gone());
    }

    /// 起動時に1つ目の VST で子が落ちても、次の子に読んだ2つ目を、あとで二重に読まない。
    #[test]
    fn an_exit_while_restoring_is_settled_before_the_next_vst() {
        let root = Root::new("settle-exit");
        let (mut control, _received) = control(&root, true);
        control.rack = vec![plugin("before")];
        control.exited.store(true, Ordering::SeqCst);
        control.restore(plugin("next").request());
        assert!(!control.child_gone());
        // 前に読んであった枠は、もういない子のもの。読み直すのはこの枠だけ。
        assert_eq!(control.rack[0].child, NO_CHILD);
        assert!(control.needs_refill());
    }

    /// 開始の命令は、結果より先に「実行し始めた」を知らせる（#1091）。
    #[test]
    fn a_start_is_announced_before_its_result() {
        for command in [Command::Start, Command::Recover(None)] {
            let root = Root::new("start-announced");
            let (mut control, received) = control(&root, false);
            control.protected = true;
            control.execute(&command);
            let notices: Vec<_> = received.try_iter().collect();
            assert!(matches!(
                notices[..],
                [Notice::Starting, Notice::Unconfigured]
            ));
        }
    }

    /// エンジンの知らせは、待たずに保存の命令になる。
    #[test]
    fn an_editor_state_event_becomes_a_command() {
        let (commands, received) = flume::unbounded();
        let (notices, kept) = flume::unbounded();
        let sink = Sink {
            levels: Arc::default(),
            notices,
            exited: Arc::default(),
            dead: Arc::default(),
            exited_generation: Arc::new(AtomicU64::new(4)),
            commands: commands.downgrade(),
            editor_states: Default::default(),
        };
        let payload = serde_json::json!({ "id": "a", "state": "s" });
        sink.send(Event::new("plugin-editor-state", &payload).unwrap())
            .unwrap();
        assert_eq!(sink.editor_states.lock().unwrap()["a"], "s");
        assert!(matches!(received.try_recv(), Ok(Command::KeepEditorStates)));

        // 落ちた知らせには、落ちた子の世代を付ける（#1102）。
        let exit = serde_json::json!({ "cause": "unknown" });
        sink.send(Event::new("audio-engine-exited", &exit).unwrap())
            .unwrap();
        assert!(matches!(
            kept.try_recv(),
            Ok(Notice::EngineExited(exit)) if exit.engine == Some(4)
        ));
        // どの子かが分かれば世代だけを残す。前の子（3）の遅れた終了で、新しい終了（4）を消さない。
        sink.exited_generation.store(3, Ordering::SeqCst);
        sink.send(Event::new("audio-engine-exited", &exit).unwrap())
            .unwrap();
        assert!(kept.try_recv().is_ok() && !sink.exited.load(Ordering::SeqCst));
        assert_eq!(sink.dead.load(Ordering::SeqCst), 4);
        // 応答の期限切れなど、世代が分からない終了には付けない。
        sink.exited_generation.store(0, Ordering::SeqCst);
        sink.send(Event::new("audio-engine-exited", &exit).unwrap())
            .unwrap();
        assert!(matches!(
            kept.try_recv(),
            Ok(Notice::EngineExited(exit)) if exit.engine.is_none()
        ));
    }

    /// 内容が同じ並びは書き直さない（書くとファイルの更新時刻が変わる）。違えば書く。
    #[test]
    fn an_unchanged_rack_is_not_written_again() {
        let root = Root::new("rack-unchanged");
        let (mut control, _received) = control(&root, false);
        let path = control.config_dir.join(RACK_FILE);
        control.rack = vec![plugin("one")];
        control.save(false);
        let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        let modified = || std::fs::metadata(&path).unwrap().modified().unwrap();

        control.save(false);
        assert_eq!(modified(), old);
        control.rack[0].state = Some("two".into());
        control.save(false);
        assert_ne!(modified(), old);
    }

    #[test]
    fn a_failed_editor_names_the_slot_and_leaves_the_saved_rack() {
        let root = Root::new("editor");
        // 途中の切り替えがある状態にして、子を起こさずに失敗させる。
        let (mut control, received) = control(&root, true);
        control.rack = vec![plugin("kept")];
        control.execute(&Command::OpenEditor("a".into()));
        let failed: Vec<Notice> = received
            .try_iter()
            .filter(|notice| matches!(notice, Notice::EditorFailed { .. }))
            .collect();
        assert!(matches!(
            &failed[..],
            [Notice::EditorFailed { id, name, message }]
                if id == "a" && name == "Comp" && !message.is_empty()
        ));
        assert_eq!(control.rack.len(), 1);
        assert_eq!(root.text(&format!("{VOICE}/gpui_rack.json")), None);
    }

    #[test]
    fn quarantining_broken_levels_reopens_safely_muted() {
        let root = Root::new("levels-muted");
        let target = format!("{MUSIC}/gpui_levels.json");
        root.write(&target, "{");
        let moved = Workspace::quarantine_broken(&root.0, Some(Purpose::Music)).unwrap();
        Workspace::mute_after_levels_quarantine(&root.0, Some(Purpose::Music), &moved).unwrap();
        let workspace = Workspace::load(&root.0, Purpose::Music).unwrap();
        assert!(workspace.levels.muted);
        assert_eq!(root.text(&format!("{target}.bad")).as_deref(), Some("{"));
    }

    /// バッファ試行中は Stop・入力ペア変更・ID 不一致の確定/復元で元設定と履歴が書き換わらない（C1/C2/M1）。
    #[test]
    fn active_trial_blocks_leave_persist_input_pair_and_mismatched_commit_or_rollback() {
        let root = Root::new("trial-guard");
        let saved_conn = r#"{"host":"WASAPI","input":"CABLE Output","output":"DAC","buffer_size":128,"sample_rate":48000}"#;
        let saved_usage = r#"[{"host":"WASAPI","input":"CABLE Output","output":"DAC","buffer_size":128,"sample_rate":48000}]"#;
        root.write(&format!("{MUSIC}/last_audio_config.json"), saved_conn);
        root.write("gpui_usage_devices.json", saved_usage);

        let (mut control, received) = control(&root, false);
        control.purpose = Purpose::Music;
        control.config_dir = root.0.join(MUSIC);
        control.active_trial = Some(ActiveTrial {
            trial_id: 7,
            original: ActiveAudioConfig {
                host: "WASAPI".into(),
                input: Some("CABLE Output".into()),
                output: Some("DAC".into()),
                buffer_size: Some(128),
                sample_rate: Some(48_000),
                ..ActiveAudioConfig::default()
            },
        });

        // C1: Stop しても active_trial は残るため、直後の leave で未確定設定を保存しない。
        control.execute(&Command::Stop);
        assert!(ActiveTrial::blocks_leave_persist(&control.active_trial));

        // C2: 試行中の入力ペア変更は拒否される。
        control.execute(&Command::UseInputPair([0, 1]));
        let rejected = received.try_iter().any(|n| {
            matches!(
                n,
                Notice::Failed {
                    command: "set_input_channels",
                    ..
                }
            )
        });
        assert!(rejected);

        // M1: trial_id 不一致の確定・復元は拒否される。
        control.execute(&Command::CommitBufferTrial { trial_id: 999 });
        control.execute(&Command::RollbackBufferTrial { trial_id: 999 });
        let notices: Vec<_> = received.try_iter().collect();
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::BufferTrialCommitted {
                trial_id: 999,
                result: Err(_)
            }
        )));
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::BufferTrialRolledBack {
                trial_id: 999,
                result: Err(_)
            }
        )));

        // 保存ファイルと履歴ファイルは 1 バイトも書き換わっていない。
        assert_eq!(
            root.text(&format!("{MUSIC}/last_audio_config.json"))
                .as_deref(),
            Some(saved_conn)
        );
        assert_eq!(
            root.text("gpui_usage_devices.json").as_deref(),
            Some(saved_usage)
        );
    }

    fn trial_control(root: &Root) -> (Control, flume::Receiver<Notice>) {
        // 途中の切り替えがある状態にして、子を起こさずに断らせる・開始を失敗させる。
        let (mut control, received) = control(root, true);
        control.purpose = Purpose::Music;
        (control, received)
    }

    #[test]
    fn a_refused_trial_says_the_audio_is_still_running() {
        let root = Root::new("trial-refused");
        let (mut control, received) = trial_control(&root);
        control.playing = true;
        control.execute(&Command::StartBufferTrial {
            trial_id: 1,
            buffer_size: 256,
        });
        control.execute(&Command::RollbackBufferTrial { trial_id: 2 });
        let notices: Vec<Notice> = received.try_iter().collect();
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::BufferTrialStarted {
                trial_id: 1,
                result: Err(failure)
            } if failure.running && !failure.restorable
        )));
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::BufferTrialRolledBack {
                trial_id: 2,
                result: Err(failure)
            } if failure.running && !failure.restorable
        )));
    }

    #[test]
    fn a_trial_that_cannot_be_restored_stops_and_can_be_retried() {
        let root = Root::new("trial-restore");
        let (mut control, received) = trial_control(&root);
        control.active_trial = Some(ActiveTrial {
            trial_id: 7,
            original: ActiveAudioConfig {
                host: "WASAPI".into(),
                output: Some("DAC".into()),
                ..ActiveAudioConfig::default()
            },
        });
        for _ in 0..2 {
            control.execute(&Command::RollbackBufferTrial { trial_id: 7 });
            let notices: Vec<Notice> = received.try_iter().collect();
            let stopped = notices
                .iter()
                .position(|n| matches!(n, Notice::NotStarted(_)));
            let answered = notices.iter().position(|n| {
                matches!(
                    n,
                    Notice::BufferTrialRolledBack {
                        trial_id: 7,
                        result: Err(failure)
                    } if !failure.running && failure.restorable
                )
            });
            assert!(stopped.is_some() && stopped < answered);
        }
    }

    #[test]
    fn asio_recycle_triggers_once_only_for_existing_asio_engine_and_recovers_on_retry() {
        let base = AsioRecycleContext {
            purpose: Purpose::Music,
            host: "ASIO",
            had_existing_engine: true,
            asio_used_in_child: true,
            armed: false,
            mode_vst_pending: false,
            child_exited: false,
        };
        assert!(should_recycle_asio_engine(base));
        assert!(should_recycle_asio_engine(AsioRecycleContext {
            host: "asio",
            ..base
        }));
        // 配信・通話モード、WASAPI、初回子プロセス、ASIO 未使用、操作ロック中、VST 切替中、クラッシュ時は対象外。
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            purpose: Purpose::Voice,
            ..base
        }));
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            host: "WASAPI",
            ..base
        }));
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            had_existing_engine: false,
            ..base
        }));
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            asio_used_in_child: false,
            ..base
        }));
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            armed: true,
            ..base
        }));
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            mode_vst_pending: true,
            ..base
        }));
        assert!(!should_recycle_asio_engine(AsioRecycleContext {
            child_exited: true,
            ..base
        }));

        // エラー判別：ホスト側拒否（操作ロック・機器 ID 照合など）では再生成せず、ASIO 開始失敗のみ対象。
        assert!(!is_asio_driver_start_error(&anyhow::anyhow!(
            "操作ロック中のため接続を変更できません"
        )));
        assert!(!is_asio_driver_start_error(&anyhow::anyhow!(
            "開始した機器のIDを確認できません。機器を選び直してください"
        )));
        assert!(is_asio_driver_start_error(&anyhow::anyhow!(
            "Stream Build Failed (Fallback exhausted): 指定された設定（サンプルレート/バッファ）はこのデバイスでサポートされていません。"
        )));
        assert!(is_asio_driver_start_error(&anyhow::anyhow!(
            "Input Stream Build Failed: DeviceNotAvailable"
        )));

        // 初回失敗 → 1 回だけ再生成 → 2 回目で成功（ドライバー側バッファ変更後の復帰経路）
        let mut state = (0usize, 0usize);
        let ok = run_with_single_asio_recycle(
            &mut state,
            |_, err| is_asio_driver_start_error(err),
            |(attempts, recycled)| {
                *attempts += 1;
                if *recycled == 0 {
                    anyhow::bail!("Stream Build Failed: StreamConfigNotSupported")
                }
                Ok(256u32)
            },
            |(_, recycled), _| {
                *recycled += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(ok, 256);
        assert_eq!(state, (2, 1));

        // ホスト側の操作ロック拒否では再生成せず 1 回で戻る（armed が壊れない）
        let mut locked = (0usize, 0usize);
        let err = run_with_single_asio_recycle::<_, ()>(
            &mut locked,
            |_, err| is_asio_driver_start_error(err),
            |(attempts, _)| {
                *attempts += 1;
                anyhow::bail!("操作ロック中のため変更できません")
            },
            |(_, recycled), _| {
                *recycled += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(locked, (1, 0));
        assert!(err.to_string().contains("操作ロック"));

        // 再試行も失敗した場合は 1 回で打ち切り、無限ループしない
        let mut fail_state = (0usize, 0usize);
        let err = run_with_single_asio_recycle::<_, ()>(
            &mut fail_state,
            |_, err| is_asio_driver_start_error(err),
            |(attempts, _)| {
                *attempts += 1;
                anyhow::bail!("Stream Build Failed attempt {}", *attempts)
            },
            |(_, recycled), _| {
                *recycled += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(fail_state, (2, 1));
        assert!(err.to_string().contains("attempt 2"));
    }
}

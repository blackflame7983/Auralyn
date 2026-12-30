//! 音楽鑑賞のホームの案内。
//! 再生元（仮想ケーブルなど）から音が届かない状態が続いたら、再生アプリの出力先を伝える。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use auralyn_core::route_eval::InputSignalState;

use crate::connect::{DevicesState, Saved};
use crate::flow::Mode;
use crate::meter::State;
use crate::session::Phase;

/// 届かない状態がこの時間続いたときだけ出す（曲の合間の無音では出さない）。
pub const SOURCE_HINT_AFTER: Duration = Duration::from_secs(5);

pub use auralyn_core::routing::{
    cable_capture_name, cable_loops, cable_playback_name, without_rate,
};

/// 再生元から届かない状態がどれだけ続いたか。
#[derive(Clone, Copy, Debug, Default)]
pub struct SourceHint {
    unheard_since: Option<Instant>,
    signal: InputSignalState,
}

impl SourceHint {
    /// 届かない状態を測り、ホームに案内を出すかを返す。
    /// アプリの音声を再生元にしているときは、アプリから直接受けるので出さない。値が届かないだけのときも、
    /// アプリの音を測れていないだけなので、無音とは数えない。
    pub fn update(&mut self, running: bool, from_app: bool, input: State, now: Instant) -> bool {
        let unheard = match input {
            State::Waiting | State::Stale if from_app => InputSignalState::Unmeasured,
            State::Silent | State::Waiting | State::Stale => InputSignalState::Silent,
            State::Stopped | State::Live => InputSignalState::Present,
        };
        if !running || unheard == InputSignalState::Present {
            *self = Self {
                unheard_since: None,
                signal: if running && input == State::Live {
                    InputSignalState::Present
                } else {
                    InputSignalState::default()
                },
            };
            return false;
        }
        let since = *self.unheard_since.get_or_insert(now);
        if now.duration_since(since) >= SOURCE_HINT_AFTER {
            self.signal = unheard;
        }
        self.silent() && !from_app
    }

    /// 入力の信号の様子。一度届いたあとは、届かない状態が続くまで、届いているものとして扱う。
    pub fn signal(&self) -> InputSignalState {
        self.signal
    }

    /// 届かない状態が続いているか（曲の合間は含まない）。ホームの案内と違い、アプリの音声でも測る。
    pub fn silent(&self) -> bool {
        self.signal == InputSignalState::Silent
    }
}

/// ホームのオーロラの見せ方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualsMode {
    /// 利用者が切っている。何も描かない。
    Off,
    /// 停止中と、値を待っているあいだの静かなオーロラ。
    Calm,
    /// 流さずに今の値だけを描く（動きを減らす設定・無音）。
    Static,
    /// 音に合わせて時間の流れで描く。
    Reactive,
}

/// オーロラの見せ方を決める。`enabled` は利用者の設定、`flow_mode` は音の流れの描き方。
pub fn visuals_mode(
    enabled: bool,
    reduce_motion: bool,
    running: bool,
    flow_mode: Mode,
) -> VisualsMode {
    if !enabled {
        VisualsMode::Off
    } else if !running || flow_mode == Mode::Hidden {
        VisualsMode::Calm
    } else if reduce_motion || matches!(flow_mode, Mode::Still | Mode::Flat) {
        VisualsMode::Static
    } else {
        VisualsMode::Reactive
    }
}

/// オーロラの光の強さ（0〜1）。`level` は平滑化した振幅で、メーターと同じ dB の目盛りに写す。
/// 無音・負の値・数でない値は 0。
pub fn aurora_energy(level: f32) -> f32 {
    crate::meter::position(level)
}

/// 保存済み設定の入力名（アプリ音声ならアプリ名、機器なら機器名）。
pub fn saved_input_name(saved: &Saved) -> Option<&str> {
    saved
        .app
        .as_ref()
        .map(|app| app.name.as_str())
        .or(saved.input.as_deref())
}

/// 音楽鑑賞ホームの舞台に出す経路の状態。
/// 未取得・取得失敗・未選択を区別し、設定済み・アプリ入力の経路を「未選択」と誤表示しない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageRoute {
    /// 再生中、または停止中の保存済み経路（`入力 → 出力`）。
    Known { text: String, flowing: bool },
    /// 機器一覧と保存済み経路を読み込み中。
    Loading,
    /// 機器一覧の取得に失敗し、経路を確認できない。
    Failed,
    /// 保存済みの経路が無い。
    Unselected,
}

/// 音楽鑑賞ホームの舞台に出す経路を決める。
pub fn stage_route(
    running: bool,
    live_input: Option<&str>,
    live_output: Option<&str>,
    saved: Option<&Saved>,
    devices_state: DevicesState,
) -> StageRoute {
    let format_route =
        |input: &str, output: &str| format!("{} → {}", without_rate(input), without_rate(output));
    if running {
        if let Some((input, output)) = live_input.zip(live_output) {
            return StageRoute::Known {
                text: format_route(input, output),
                flowing: true,
            };
        }
    }
    if let Some((input, output)) = saved.and_then(|s| saved_input_name(s).zip(s.output.as_deref()))
    {
        return StageRoute::Known {
            text: format_route(input, output),
            flowing: false,
        };
    }
    match devices_state {
        DevicesState::Loading => StageRoute::Loading,
        DevicesState::Failed => StageRoute::Failed,
        DevicesState::Ready => StageRoute::Unselected,
    }
}

/// ホームで利用者にいちばん先に見せたい状況。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeFocus {
    /// はじめての設定。
    FirstRun,
    /// 音声エンジンが落ちて、始め直していない。
    Recovery,
    /// 停止中。
    Stopped,
    /// 実行中だが無音。
    Silent,
    /// 実行中で音が流れている。
    Live,
}

/// ホームの焦点を決める。復旧、はじめての設定、停止、無音の順に優先する。
pub fn home_focus(first_run: bool, has_recovery: bool, running: bool, silent: bool) -> HomeFocus {
    if has_recovery {
        HomeFocus::Recovery
    } else if first_run {
        HomeFocus::FirstRun
    } else if !running {
        HomeFocus::Stopped
    } else if silent {
        HomeFocus::Silent
    } else {
        HomeFocus::Live
    }
}

/// オーロラが持つ起伏の履歴の長さ。
pub const AURORA_HISTORY: usize = 96;
/// 音が止まってから、余韻が消えるまでの秒数。
pub const AFTERGLOW_SECS: f32 = 1.8;
/// 音が鳴り始めてから、オーロラが満ちるまでの秒数。
const ATTACK_SECS: f32 = 0.2;
/// 余韻がこれ以下になったら静止とみなす。
const AFTERGLOW_FLOOR: f32 = 0.001;
/// 起伏の基準（ゆっくりした平均）の時定数。
const BASELINE_SECS: f32 = 1.2;
/// 振れ幅が広がるとき・狭まるときの時定数。
const SPREAD_RISE_SECS: f32 = 0.15;
const SPREAD_FALL_SECS: f32 = 2.0;
/// 振れ幅の初期値と下限（目盛り上の位置。0.02 は約 1.2 dB）。下限が無いと、ごく小さな揺れまで拡大する。
const SPREAD_INIT: f32 = 0.04;
const SPREAD_MIN: f32 = 0.02;
/// 基準からのずれを起伏に写すときの、振れ幅に対する倍率。
const SPREAD_REACH: f32 = 2.5;
/// 起伏の値のうち、音の大きさそのものが占める割合。残りは基準からのずれ。
const ABSOLUTE_SHARE: f32 = 0.3;
/// この位置（約 −48 dBFS）より小さい音は、ずれの拡大を弱めて静かに描く。
const QUIET_GATE: f32 = 0.2;
/// 地の光をならす時定数。
const GLOW_SECS: f32 = 0.25;
/// 余韻のあいだに波が沈む時定数。
const SINK_SECS: f32 = 0.9;
/// 位相を折り返す周期。0.01 刻みの係数をかけて使っても継ぎ目が出ない長さにする。
const PHASE_PERIOD: f32 = std::f32::consts::TAU * 100.0;

/// 描画に渡す前の、多層オーロラと余韻の状態。
///
/// メーターの dB の値をそのまま描くと、音圧の高い曲はほぼ平らになる。
/// そこで、ゆっくり追う基準からのずれを拡大して起伏にする。
/// 音が止まったあとは [`AFTERGLOW_SECS`] 秒かけて地平へ沈める。
#[derive(Clone, Debug)]
pub struct AuroraState {
    history: VecDeque<f32>,
    /// 起伏の基準。`None` は、まだ音を受けていない。
    baseline: Option<f32>,
    spread: f32,
    energy: f32,
    afterglow: f32,
    phase: f32,
    animating: bool,
    still: bool,
}

impl Default for AuroraState {
    fn default() -> Self {
        Self {
            history: VecDeque::with_capacity(AURORA_HISTORY),
            baseline: None,
            spread: SPREAD_INIT,
            energy: 0.0,
            afterglow: 0.0,
            phase: 0.0,
            animating: false,
            still: false,
        }
    }
}

impl AuroraState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 描画の周期ごとに進める。余韻は音の値が変わらなくても進むので、[`Self::is_animating`] の間は呼び続ける。
    ///
    /// - `enabled`：利用者の演出の設定。切ると直ちにすべて消す。
    /// - `silent`：音が来ていない。`running && !silent` で、`level` が −60 dBFS より大きいときだけ
    ///   音が鳴っているとみなす。
    /// - `level`：平滑化した**線形の振幅**（`Meter::smoothed()`、0.0〜1.0）。dB やメーター上の位置は渡さない
    ///   （中で [`crate::meter::position`] により −60〜0 dBFS の目盛りに写す）。数でない値・負の値は 0。
    /// - `dt_secs`：前の呼び出しからの秒数。0 以下・数でない値は時間を進めない。
    /// - `reduce_motion`：流さず、余韻も付けず、今の値を1点だけ持つ。
    pub fn update(
        &mut self,
        enabled: bool,
        running: bool,
        silent: bool,
        level: f32,
        dt_secs: f32,
        reduce_motion: bool,
    ) {
        if !enabled {
            self.settle();
            self.still = false;
            return;
        }
        let dt = if dt_secs.is_finite() {
            dt_secs.max(0.0)
        } else {
            0.0
        };
        // メーターの下限（−60 dBFS）より小さい雑音だけなら、無音と同じく余韻へ移る。
        let audible = crate::meter::position(level) > 0.0;
        let live = running && !silent && audible;
        self.still = reduce_motion;
        if reduce_motion {
            self.settle();
            if live {
                self.history.push_back(crate::meter::position(level));
                self.afterglow = 1.0;
            }
        } else if live {
            self.flow_live(crate::meter::position(level), dt);
        } else {
            self.fade(dt);
        }
    }

    /// 音が鳴っている間の1周期。
    fn flow_live(&mut self, position: f32, dt: f32) {
        self.animating = true;
        self.afterglow = (self.afterglow + dt / ATTACK_SECS).min(1.0);
        let baseline = *self.baseline.get_or_insert(position);
        let deviation = position - baseline;
        self.baseline = Some(baseline + deviation * approach(dt, BASELINE_SECS));
        let tau = if deviation.abs() > self.spread {
            SPREAD_RISE_SECS
        } else {
            SPREAD_FALL_SECS
        };
        self.spread += (deviation.abs() - self.spread) * approach(dt, tau);
        let variation =
            (0.5 + deviation / (self.spread.max(SPREAD_MIN) * SPREAD_REACH)).clamp(0.0, 1.0);
        let gate = (position / QUIET_GATE).clamp(0.0, 1.0);
        let crest =
            (ABSOLUTE_SHARE * position + (1.0 - ABSOLUTE_SHARE) * variation * gate).clamp(0.0, 1.0);
        self.energy += (crest - self.energy) * approach(dt, GLOW_SECS);
        self.advance_phase(dt * (0.45 + 0.65 * self.energy));
        if dt > 0.0 {
            self.push(crest);
        }
    }

    /// 音が止まったあとの1周期。余韻を減らし、波を沈める。
    fn fade(&mut self, dt: f32) {
        self.afterglow = (self.afterglow - dt / AFTERGLOW_SECS).max(0.0);
        if self.afterglow <= AFTERGLOW_FLOOR {
            self.settle();
            return;
        }
        self.animating = true;
        self.advance_phase(dt * 0.25 * self.afterglow);
        if dt > 0.0 {
            if let Some(last) = self.history.back().copied() {
                self.push(last * (-dt / SINK_SECS).exp());
            }
        }
    }

    /// 何も描かない静止の状態にする。
    fn settle(&mut self) {
        self.history.clear();
        self.baseline = None;
        self.spread = SPREAD_INIT;
        self.energy = 0.0;
        self.afterglow = 0.0;
        self.animating = false;
    }

    fn push(&mut self, sample: f32) {
        if self.history.len() == AURORA_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(sample);
    }

    fn advance_phase(&mut self, step: f32) {
        self.phase = (self.phase + step).rem_euclid(PHASE_PERIOD);
    }

    /// 次の周期も描き直すか。音が鳴っている間と、余韻が残っている間だけ `true`。
    pub fn is_animating(&self) -> bool {
        self.animating
    }

    /// 余韻の量（0〜1）。
    pub fn afterglow(&self) -> f32 {
        self.afterglow
    }

    /// 地の光の強さ（0〜1）。余韻とともに消える。動きを減らす設定では、刻々と明るさを変えないよう 0。
    pub fn glow(&self) -> f32 {
        if self.still {
            0.0
        } else {
            (self.energy * self.afterglow).clamp(0.0, 1.0)
        }
    }

    /// 流れの位相（ラジアン）。
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// 起伏の値（0〜1）。古い順。
    pub fn samples(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.history.iter().copied()
    }

    /// 波を描くか。
    pub fn has_wave(&self) -> bool {
        !self.history.is_empty() && self.afterglow > 0.0
    }
}

/// 時定数 `tau` の指数移動平均で、`dt` 秒のあいだに目標へ近づく割合。
fn approach(dt: f32, tau: f32) -> f32 {
    1.0 - (-dt / tau).exp()
}

/// 自動開始を判断する材料。
#[derive(Clone, Copy, Debug)]
pub struct AutoStart {
    /// 音楽鑑賞のワークスペース。
    pub music: bool,
    /// 利用者が自動開始を入れている。
    pub opt_in_enabled: bool,
    /// このワークスペースを開いてから、自動開始を試した。
    pub already_attempted: bool,
    pub phase: Phase,
    pub devices: DevicesState,
    /// 保存した機器が、いまの一覧にある（[`crate::connect::can_resume`]）。
    pub can_resume: bool,
    /// ワークスペースを切り替えた直後で、確かめる接続がある。
    pub has_next_draft: bool,
    /// 復旧の案内が出ている。
    pub has_recovery: bool,
    /// はじめての設定が済んでいない。
    pub first_run: bool,
    /// 保存した入力がアプリの音声（どのアプリかを利用者が確かめてから始める）。
    pub from_app: bool,
    /// 使い道の切り替えを確かめたり待ったりしていない。
    pub switch_idle: bool,
}

/// 音声を自動で始めるか。声のワークスペースでは始めない。
/// 呼ぶ側は `true` を受けたら `already_attempted` を立てる（手で止めたあとに始め直さない）。
pub fn should_auto_start(conditions: AutoStart) -> bool {
    let AutoStart {
        music,
        opt_in_enabled,
        already_attempted,
        phase,
        devices,
        can_resume,
        has_next_draft,
        has_recovery,
        first_run,
        from_app,
        switch_idle,
    } = conditions;
    music
        && opt_in_enabled
        && !already_attempted
        && phase == Phase::Stopped
        && devices == DevicesState::Ready
        && can_resume
        && !has_next_draft
        && !has_recovery
        && !first_run
        && !from_app
        && switch_idle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_tags_from_the_engine_are_removed_and_other_brackets_kept() {
        assert_eq!(
            without_rate("Voicemeeter In 2 [44/48/96kHz]"),
            "Voicemeeter In 2"
        );
        assert_eq!(without_rate("Mic (2) [48kHz]"), "Mic (2)");
        assert_eq!(without_rate("Mic [USB]"), "Mic [USB]");
        assert_eq!(without_rate("Mic [44.1kHz, 48kHz]"), "Mic [44.1kHz, 48kHz]");
    }

    #[test]
    fn only_known_cable_names_map_to_their_playback_side() {
        assert_eq!(
            cable_playback_name("CABLE Output").as_deref(),
            Some("CABLE Input")
        );
        assert_eq!(
            cable_playback_name("cable-b output (VB-Audio Virtual Cable B) [48 kHz]").as_deref(),
            Some("CABLE-B Input")
        );
        assert_eq!(cable_playback_name("CABLE Input"), None);
        assert_eq!(cable_playback_name("CABLE Output [48 kHz] "), None);
        assert_eq!(
            cable_playback_name(" CABLE Output ").as_deref(),
            Some("CABLE Input")
        );
        assert_eq!(cable_playback_name("CABLEOutput"), None);
        assert_eq!(cable_playback_name("Voicemeeter Out B1"), None);
        assert_eq!(cable_playback_name("CABLE Output (a) (b)"), None);
    }

    #[test]
    fn only_the_same_cable_loops() {
        for (input, output) in [
            ("CABLE Output", "CABLE Input"),
            (
                "CABLE Output (VB-Audio Virtual Cable) [48kHz]",
                "CABLE In 16ch (VB-Audio Virtual Cable)",
            ),
            ("CABLE-A Output (VB-Audio Cable A)", "cable-a input"),
            ("CABLE-B Output", "CABLE-B In 16ch"),
        ] {
            assert!(cable_loops(input, output), "{input} -> {output}");
        }
        for (input, output) in [
            ("CABLE Output", "CABLE-A Input"),
            ("CABLE-A Output", "CABLE-B In 16ch"),
            ("CABLE-B Output", "CABLE Input"),
            ("CABLE Output", "Speakers"),
            ("CABLE Output", "Voicemeeter Input"),
            ("Voicemeeter Out B1", "CABLE Input"),
            ("Microphone", "CABLE Input"),
        ] {
            assert!(!cable_loops(input, output), "{input} -> {output}");
        }
    }

    const FLOW_MODES: [Mode; 4] = [Mode::Hidden, Mode::Flowing, Mode::Still, Mode::Flat];

    #[test]
    fn disabled_visuals_are_off_in_every_state() {
        for reduce_motion in [false, true] {
            for running in [false, true] {
                for flow in FLOW_MODES {
                    assert_eq!(
                        visuals_mode(false, reduce_motion, running, flow),
                        VisualsMode::Off
                    );
                }
            }
        }
    }

    #[test]
    fn visuals_rest_while_stopped_or_waiting_for_levels() {
        for reduce_motion in [false, true] {
            for flow in FLOW_MODES {
                assert_eq!(
                    visuals_mode(true, reduce_motion, false, flow),
                    VisualsMode::Calm
                );
            }
            assert_eq!(
                visuals_mode(true, reduce_motion, true, Mode::Hidden),
                VisualsMode::Calm
            );
        }
    }

    #[test]
    fn visuals_do_not_scroll_with_reduced_motion_or_silence() {
        for flow in [Mode::Flowing, Mode::Still, Mode::Flat] {
            assert_eq!(visuals_mode(true, true, true, flow), VisualsMode::Static);
        }
        for flow in [Mode::Still, Mode::Flat] {
            assert_eq!(visuals_mode(true, false, true, flow), VisualsMode::Static);
        }
        assert_eq!(
            visuals_mode(true, false, true, Mode::Flowing),
            VisualsMode::Reactive
        );
    }

    #[test]
    fn aurora_energy_follows_the_meter_scale_and_ignores_bad_levels() {
        for level in [0.0, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e-6] {
            assert_eq!(aurora_energy(level), 0.0, "{level}");
        }
        assert_eq!(aurora_energy(1.0), 1.0);
        assert_eq!(aurora_energy(4.0), 1.0);
        let quiet = aurora_energy(0.01);
        let loud = aurora_energy(0.5);
        assert!(0.0 < quiet && quiet < loud && loud < 1.0, "{quiet} {loud}");
    }

    #[test]
    fn home_focus_prefers_recovery_then_first_run_then_the_audio_state() {
        for first_run in [false, true] {
            for running in [false, true] {
                for silent in [false, true] {
                    assert_eq!(
                        home_focus(first_run, true, running, silent),
                        HomeFocus::Recovery
                    );
                }
            }
        }
        for running in [false, true] {
            for silent in [false, true] {
                assert_eq!(
                    home_focus(true, false, running, silent),
                    HomeFocus::FirstRun
                );
            }
        }
        for silent in [false, true] {
            assert_eq!(home_focus(false, false, false, silent), HomeFocus::Stopped);
        }
        assert_eq!(home_focus(false, false, true, true), HomeFocus::Silent);
        assert_eq!(home_focus(false, false, true, false), HomeFocus::Live);
    }

    #[test]
    fn hint_waits_for_a_sustained_silence_from_a_device() {
        let start = Instant::now();
        let mut hint = SourceHint::default();
        assert!(!hint.update(true, false, State::Silent, start));
        assert!(!hint.update(true, false, State::Silent, start + Duration::from_secs(4)));
        assert!(hint.update(true, false, State::Silent, start + SOURCE_HINT_AFTER));
        assert!(!hint.update(true, false, State::Live, start + Duration::from_secs(6)));
        assert!(!hint.update(true, false, State::Silent, start + Duration::from_secs(7)));
        assert!(!hint.update(true, true, State::Silent, start + Duration::from_secs(20)));
        assert!(!hint.update(
            false,
            false,
            State::Stopped,
            start + Duration::from_secs(30)
        ));
    }

    #[test]
    fn app_silence_is_measured_without_the_home_hint() {
        let start = Instant::now();
        let mut hint = SourceHint::default();
        let at = |secs| start + Duration::from_secs(secs);
        assert!(!hint.update(true, true, State::Silent, at(0)));
        assert!(!hint.update(true, true, State::Silent, at(4)));
        assert!(!hint.silent(), "曲の合間");
        assert!(!hint.update(true, true, State::Silent, at(5)));
        assert!(hint.silent());
        hint.update(true, true, State::Live, at(6));
        assert!(!hint.silent());
        // 値が届かない間は、測れていないだけで無音とは言わない。
        for unmeasured in [State::Waiting, State::Stale] {
            hint.update(true, true, unmeasured, at(10));
            hint.update(true, true, unmeasured, at(20));
            assert!(!hint.silent(), "{unmeasured:?}");
            // 届いているとも言わない。
            assert_eq!(hint.signal(), InputSignalState::Unmeasured);
        }
    }

    #[test]
    fn signal_is_not_claimed_before_the_first_sound() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        for from_app in [false, true] {
            let mut hint = SourceHint::default();
            for quiet in [State::Waiting, State::Silent] {
                hint.update(true, from_app, quiet, at(0));
                assert_eq!(hint.signal(), InputSignalState::Unmeasured, "{quiet:?}");
            }
            // 一度届けば、曲間では替えない。
            hint.update(true, from_app, State::Live, at(1));
            hint.update(true, from_app, State::Silent, at(2));
            assert_eq!(hint.signal(), InputSignalState::Present);
            // 始め直したら、届くまでまた言わない。
            hint.update(false, from_app, State::Stopped, at(3));
            hint.update(true, from_app, State::Silent, at(4));
            assert_eq!(hint.signal(), InputSignalState::Unmeasured);
        }
    }

    #[test]
    fn stage_route_uses_app_audio_and_distinguishes_loading_failed_and_unselected() {
        let app_saved = Saved {
            host: "WASAPI".into(),
            input: None,
            output: Some("TOPPING USB DAC [48kHz]".into()),
            app: Some(crate::connect::AppSource {
                key: "chrome.exe".into(),
                name: "Chrome".into(),
                route: "Dummy".into(),
            }),
            ..Saved::default()
        };
        assert_eq!(
            stage_route(false, None, None, Some(&app_saved), DevicesState::Ready),
            StageRoute::Known {
                text: "Chrome → TOPPING USB DAC".into(),
                flowing: false,
            }
        );
        assert_eq!(
            stage_route(
                true,
                Some("Voicemeeter [44kHz]"),
                Some("TOPPING [44kHz]"),
                Some(&app_saved),
                DevicesState::Ready
            ),
            StageRoute::Known {
                text: "Voicemeeter → TOPPING".into(),
                flowing: true,
            }
        );
        assert_eq!(
            stage_route(false, None, None, None, DevicesState::Loading),
            StageRoute::Loading
        );
        assert_eq!(
            stage_route(false, None, None, None, DevicesState::Failed),
            StageRoute::Failed
        );
        assert_eq!(
            stage_route(false, None, None, None, DevicesState::Ready),
            StageRoute::Unselected
        );
    }

    /// 試験の1周期（秒）。
    const DT: f32 = 0.016;

    /// `secs` 秒ぶん、音が鳴っている状態で進める。`level` は経過秒から線形の振幅を返す。
    fn play(aurora: &mut AuroraState, secs: f32, level: impl Fn(f32) -> f32) {
        for i in 0..(secs / DT) as u32 {
            aurora.update(true, true, false, level(i as f32 * DT), DT, false);
        }
    }

    /// −8〜−2 dBFS を 0.5 秒周期で揺れる、音圧の高い曲。
    fn loud_music(at: f32) -> f32 {
        0.595 + 0.195 * (at * std::f32::consts::TAU * 2.0).sin()
    }

    #[test]
    fn loud_compressed_music_still_undulates() {
        let mut aurora = AuroraState::new();
        play(&mut aurora, 6.0, loud_music);
        assert_eq!(aurora.samples().len(), AURORA_HISTORY);
        let (low, high) = aurora
            .samples()
            .fold((1.0f32, 0.0f32), |(low, high), v| (low.min(v), high.max(v)));
        assert!(high - low >= 0.25, "{low} {high}");
        assert!(0.0 <= low && high <= 1.0, "{low} {high}");
    }

    #[test]
    fn afterglow_fades_over_two_seconds_after_pause_and_stop() {
        for running in [true, false] {
            let mut aurora = AuroraState::new();
            play(&mut aurora, 3.0, loud_music);
            assert_eq!(aurora.afterglow(), 1.0);
            assert!(aurora.glow() > 0.0 && aurora.has_wave());

            let mut elapsed = 0.0;
            let mut before = (aurora.afterglow(), aurora.glow());
            let first_sample = aurora.samples().last().unwrap();
            for checkpoint in [0.5, 1.0] {
                while elapsed < checkpoint {
                    aurora.update(true, running, true, 0.0, DT, false);
                    elapsed += DT;
                    let now = (aurora.afterglow(), aurora.glow());
                    assert!(now.0 < before.0 && now.1 < before.1, "{before:?} {now:?}");
                    before = now;
                }
                assert!(aurora.is_animating() && aurora.afterglow() > 0.0);
                assert!(aurora.has_wave());
                assert!(aurora.samples().last().unwrap() < first_sample);
            }
            while elapsed < 2.0 {
                aurora.update(true, running, true, 0.0, DT, false);
                elapsed += DT;
            }
            assert_eq!(aurora.afterglow(), 0.0);
            assert_eq!(aurora.glow(), 0.0);
            assert_eq!(aurora.samples().len(), 0);
            assert!(!aurora.is_animating() && !aurora.has_wave());
        }
    }

    #[test]
    fn disabling_visuals_clears_the_aurora_at_once() {
        let mut aurora = AuroraState::new();
        play(&mut aurora, 1.0, loud_music);
        aurora.update(false, true, false, 0.5, DT, false);
        assert_eq!(aurora.afterglow(), 0.0);
        assert_eq!(aurora.glow(), 0.0);
        assert_eq!(aurora.samples().len(), 0);
        assert!(!aurora.is_animating() && !aurora.has_wave());
    }

    #[test]
    fn reduced_motion_holds_one_sample_and_never_animates() {
        let mut aurora = AuroraState::new();
        let phase = aurora.phase();
        for i in 0..100 {
            aurora.update(true, true, false, loud_music(i as f32 * DT), DT, true);
            assert_eq!(aurora.samples().len(), 1);
            assert_eq!(aurora.afterglow(), 1.0);
            assert_eq!(aurora.glow(), 0.0);
            assert!(!aurora.is_animating());
        }
        assert_eq!(aurora.phase(), phase);
        aurora.update(true, true, true, 0.0, DT, true);
        assert_eq!(aurora.samples().len(), 0);
        assert_eq!(aurora.afterglow(), 0.0);
        assert!(!aurora.is_animating());
    }

    #[test]
    fn bad_levels_and_time_steps_stay_in_range() {
        let mut aurora = AuroraState::new();
        for level in [f32::NAN, f32::INFINITY, -1.0, 4.0] {
            for dt in [f32::NAN, f32::INFINITY, -1.0, 0.0, DT, 60.0] {
                aurora.update(true, true, false, level, dt, false);
                assert!((0.0..=1.0).contains(&aurora.afterglow()));
                assert!((0.0..=1.0).contains(&aurora.glow()));
                assert!(aurora.phase().is_finite());
                assert!(aurora.samples().all(|v| (0.0..=1.0).contains(&v)));
            }
        }
    }

    /// 自動開始の条件がすべてそろった状態。
    fn ready() -> AutoStart {
        AutoStart {
            music: true,
            opt_in_enabled: true,
            already_attempted: false,
            phase: Phase::Stopped,
            devices: DevicesState::Ready,
            can_resume: true,
            has_next_draft: false,
            has_recovery: false,
            first_run: false,
            from_app: false,
            switch_idle: true,
        }
    }

    #[test]
    fn app_audio_is_never_started_automatically() {
        assert!(!should_auto_start(AutoStart {
            from_app: true,
            ..ready()
        }));
    }

    #[test]
    fn a_pending_workspace_switch_blocks_auto_start() {
        assert!(!should_auto_start(AutoStart {
            switch_idle: false,
            ..ready()
        }));
    }

    #[test]
    fn a_tiny_noise_floor_fades_out_like_silence() {
        let mut aurora = AuroraState::new();
        play(&mut aurora, 3.0, loud_music);
        let mut elapsed = 0.0;
        while elapsed < 2.0 {
            aurora.update(true, true, false, 1e-4, DT, false);
            assert!(aurora.afterglow() < 1.0);
            elapsed += DT;
        }
        assert_eq!(aurora.afterglow(), 0.0);
        assert!(!aurora.is_animating() && !aurora.has_wave());
    }

    #[test]
    fn auto_start_runs_when_every_condition_holds() {
        assert!(should_auto_start(ready()));
    }

    #[test]
    fn any_single_unmet_condition_blocks_auto_start() {
        let blocked: [fn(&mut AutoStart); 7] = [
            |c| c.music = false,
            |c| c.opt_in_enabled = false,
            |c| c.already_attempted = true,
            |c| c.can_resume = false,
            |c| c.has_next_draft = true,
            |c| c.has_recovery = true,
            |c| c.first_run = true,
        ];
        for (index, block) in blocked.into_iter().enumerate() {
            let mut conditions = ready();
            block(&mut conditions);
            assert!(!should_auto_start(conditions), "{index}: {conditions:?}");
        }
        for phase in [
            Phase::Unconfigured,
            Phase::Starting,
            Phase::Running,
            Phase::Stopping,
        ] {
            assert!(
                !should_auto_start(AutoStart { phase, ..ready() }),
                "{phase:?}"
            );
        }
        for devices in [DevicesState::Loading, DevicesState::Failed] {
            assert!(
                !should_auto_start(AutoStart { devices, ..ready() }),
                "{devices:?}"
            );
        }
    }
}

//! 音楽鑑賞のホームの案内。
//! 再生元（仮想ケーブルなど）から音が届かない状態が続いたら、再生アプリの出力先を伝える。

use std::time::{Duration, Instant};

use crate::connect::{DevicesState, Saved};
use crate::flow::Mode;
use crate::meter::State;

/// 届かない状態がこの時間続いたときだけ出す（曲の合間の無音では出さない）。
pub const SOURCE_HINT_AFTER: Duration = Duration::from_secs(5);

/// 名前の末尾の「 [48kHz]」「 [44/48/96kHz]」のような周波数の札を除く（札のあとに空白があれば除かない）。
pub fn without_rate(name: &str) -> &str {
    let Some(body) = name
        .len()
        .checked_sub(4)
        .filter(|&end| name.is_char_boundary(end) && name[end..].eq_ignore_ascii_case("kHz]"))
        .map(|end| &name[..end])
    else {
        return name;
    };
    let Some(open) = body.rfind('[') else {
        return name;
    };
    let inner = &body[open + 1..];
    if inner.is_empty()
        || !inner
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | ',') || c.is_whitespace())
    {
        return name;
    }
    body[..open].trim_end()
}

/// VB-CABLE（CABLE / CABLE-A / CABLE-B）の組の印（"" / "-A" / "-B"）。ほかの機器は推測しない。
fn cable_family(name: &str, side: &str) -> Option<String> {
    let name = without_rate(name).trim();
    let rest = name
        .get(..5)
        .filter(|head| head.eq_ignore_ascii_case("CABLE"))
        .map(|_| &name[5..])?;
    let (family, rest) = match rest.get(..2) {
        Some(tag) if tag.eq_ignore_ascii_case("-A") || tag.eq_ignore_ascii_case("-B") => {
            (tag.to_ascii_uppercase(), &rest[2..])
        }
        _ => (String::new(), rest),
    };
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let rest = rest
        .get(..side.len())
        .filter(|word| word.eq_ignore_ascii_case(side))
        .map(|_| &rest[side.len()..])?
        .trim_start();
    let tail_ok = rest.is_empty()
        || (rest.starts_with('(') && rest.ends_with(')') && !rest[1..rest.len() - 1].contains(')'));
    tail_ok.then_some(family)
}

/// 録音側（CABLE Output）を再生元にしているとき、再生アプリが出力する先（CABLE Input）。
pub fn cable_playback_name(input: &str) -> Option<String> {
    cable_family(input, "Output").map(|family| format!("CABLE{family} Input"))
}

/// 再生元の録音側と出力先が同じ VB-CABLE か（音が回り続ける）。名前で分かる組だけを判定する。
pub fn cable_loops(input: &str, output: &str) -> bool {
    cable_family(input, "Output").is_some_and(|family| {
        ["Input", "In 16ch"]
            .iter()
            .any(|side| cable_family(output, side).as_ref() == Some(&family))
    })
}

/// 再生元から届かない状態がどれだけ続いたか。
#[derive(Clone, Copy, Debug, Default)]
pub struct SourceHint {
    quiet_since: Option<Instant>,
}

impl SourceHint {
    /// 案内を出すか。アプリの音声を再生元にしているときは、アプリから直接受けるので出さない。
    pub fn update(&mut self, running: bool, from_app: bool, input: State, now: Instant) -> bool {
        let quiet =
            running && !from_app && matches!(input, State::Waiting | State::Stale | State::Silent);
        if !quiet {
            self.quiet_since = None;
            return false;
        }
        let since = *self.quiet_since.get_or_insert(now);
        now.duration_since(since) >= SOURCE_HINT_AFTER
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
}

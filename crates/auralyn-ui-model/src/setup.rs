//! はじめての設定：使い道を選び、マイクと出力先を勧める。
//! ここでは WASAPI だけを扱う（ASIO は接続の画面で選ぶ）。

use crate::connect::{Device, Purpose};
use crate::music::cable_playback_name;

/// 使い道。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    /// OBS で配信する（仮想ケーブルへ送る）。
    Obs,
    /// Discord などで通話する（仮想ケーブルへ送る）。
    Chat,
    /// 自分で聴く（ヘッドホン・スピーカーへ出す）。
    Listen,
    /// 再生の音（仮想ケーブル・ステレオミキサー）に VST を通して、ヘッドホン・スピーカーで聴く。
    Music,
}

impl Goal {
    pub const ALL: [Goal; 4] = [Goal::Obs, Goal::Chat, Goal::Listen, Goal::Music];

    /// 入力の使い道。
    pub fn purpose(self) -> Purpose {
        if self == Goal::Music {
            Purpose::Music
        } else {
            Purpose::Voice
        }
    }

    /// 仮想ケーブルへ送る使い道か。
    pub fn sends_to_cable(self) -> bool {
        matches!(self, Goal::Obs | Goal::Chat)
    }
}

fn contains_any(name: &str, words: &[&str]) -> bool {
    let name = name.to_lowercase();
    words.iter().any(|word| name.contains(word))
}

/// 仮想ケーブルの出力（OBS・通話アプリへ送る口）。
pub fn is_virtual_output(name: &str) -> bool {
    contains_any(name, &["cable", "voicemeeter"])
}

/// 再生の音を取り込む入力（マイクではない）。
pub fn is_playback_input(name: &str) -> bool {
    let name = name.to_lowercase();
    let compact: String = name.split_whitespace().collect();
    contains_any(
        &name,
        &[
            "cable",
            "voicemeeter",
            "再生リダイレクト",
            "loopback",
            "ループバック",
        ],
    ) || ["stereomix", "ステレオミキサー", "whatuhear", "waveout"]
        .iter()
        .any(|word| compact.contains(word))
}

fn wasapi(devices: &[Device], is_input: bool) -> Vec<&Device> {
    devices
        .iter()
        .filter(|d| d.is_input == is_input && d.host.eq_ignore_ascii_case("wasapi"))
        .collect()
}

/// 入力に選べる機器：音楽を聴くなら再生の音の取り込み、ほかはマイク。
pub fn inputs(goal: Goal, devices: &[Device]) -> Vec<&Device> {
    wasapi(devices, true)
        .into_iter()
        .filter(|d| is_playback_input(&d.name) == (goal == Goal::Music))
        .collect()
}

/// 勧める入力の位置。音楽は候補が1つだけならそれ、ほかは `recommend_microphone`。
pub fn recommend_input(goal: Goal, inputs: &[&Device]) -> Option<usize> {
    match goal {
        Goal::Music => (inputs.len() == 1).then_some(0),
        _ => recommend_microphone(inputs),
    }
}

/// 出力先に選べる出力（WASAPI）。音楽を聴くときは仮想ケーブルを外す（再生の音の取り込み口へ戻すと、音が回り続ける）。
pub fn outputs(goal: Goal, devices: &[Device]) -> Vec<&Device> {
    wasapi(devices, false)
        .into_iter()
        .filter(|d| goal != Goal::Music || !is_virtual_output(&d.name))
        .collect()
}

/// 勧めるマイクの位置：名前からマイクと分かるものが1つだけならそれ、無ければ候補が1つだけならそれ。迷うなら勧めない。
pub fn recommend_microphone(microphones: &[&Device]) -> Option<usize> {
    let named: Vec<usize> = (0..microphones.len())
        .filter(|&i| {
            contains_any(
                &microphones[i].name,
                &["microphone", "マイク", "headset", "ヘッドセット"],
            ) || microphones[i]
                .name
                .to_lowercase()
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| word == "mic")
        })
        .collect();
    match named.as_slice() {
        [only] => Some(*only),
        [] if microphones.len() == 1 => Some(0),
        _ => None,
    }
}

/// 勧める出力先の位置。配信・通話は仮想ケーブルが1つだけならそれ、自分で聴くなら Windows の既定（仮想ケーブルでなく、1つだけ）。
pub fn recommend_output(goal: Goal, outputs: &[&Device]) -> Option<usize> {
    let found: Vec<usize> = (0..outputs.len())
        .filter(|&i| {
            let output = outputs[i];
            if goal.sends_to_cable() {
                is_virtual_output(&output.name)
            } else {
                output.is_default && !is_virtual_output(&output.name)
            }
        })
        .collect();
    match found.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// 一覧を入れ直したときに選ぶ行。前に選んでいたもの（`kept`）が残っていればそれ、無ければ勧め。
pub fn keep_or(kept: Option<&str>, labels: &[String], recommended: Option<usize>) -> Option<usize> {
    kept.and_then(|kept| labels.iter().position(|l| l == kept))
        .or(recommended)
}

/// 選んでいる機器の覚え書き。一覧を読み直した後も、同じ機器かを見分ける。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// 今の一覧での位置。
    row: usize,
    id: Option<String>,
    /// 一覧で1台だけの名前。同じ名前が並ぶときは、名前では見分けられないので `None`。
    name: Option<String>,
}

/// 条件に合う機器が1台だけなら、その位置。
fn only(devices: &[&Device], matches: impl Fn(&Device) -> bool) -> Option<usize> {
    let mut rows = (0..devices.len()).filter(|&row| matches(devices[row]));
    rows.next().filter(|_| rows.next().is_none())
}

impl Held {
    fn new(row: usize, devices: &[&Device]) -> Self {
        let device = devices[row];
        Self {
            row,
            id: device.id.clone(),
            name: only(devices, |d| d.name == device.name).map(|_| device.name.clone()),
        }
    }

    /// 同じ機器の位置。ID で探し、どちらかに ID が無いときだけ、1台だけの名前で探す。
    fn find(&self, devices: &[&Device]) -> Option<usize> {
        self.id
            .as_deref()
            .and_then(|id| only(devices, |d| d.id.as_deref() == Some(id)))
            .or_else(|| {
                let name = self.name.as_deref()?;
                only(devices, |d| d.name == name)
                    .filter(|&row| self.id.is_none() || devices[row].id.is_none())
            })
    }
}

/// 入力・出力先の欄の選び方の状態。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// まだ選べていない（候補が無い・迷って勧められない）。勧めるものが決まれば選ぶ。
    #[default]
    Unset,
    Held(Held),
    /// 選んでいた機器が一覧から消えた。選び直すまで、勧めも元の機器も選ばない。
    Lost,
}

impl Choice {
    /// 欄で今選んでいる行（`devices` の位置）を取り込む。一覧を入れ直す前に、入れ直す前の一覧で呼ぶ。
    pub fn sync(&mut self, selected: Option<usize>, devices: &[&Device]) {
        match (&*self, selected) {
            (Choice::Held(held), Some(row)) if held.row == row => {}
            (_, Some(row)) => *self = Choice::Held(Held::new(row, devices)),
            (Choice::Held(_), None) => *self = Choice::Lost,
            (_, None) => {}
        }
    }

    /// 新しい一覧で選ぶ行。
    pub fn refresh(&mut self, devices: &[&Device], recommended: Option<usize>) -> Option<usize> {
        let (row, known_id) = match self {
            Choice::Unset => (recommended, None),
            Choice::Held(held) => (held.find(devices), held.id.take()),
            Choice::Lost => (None, None),
        };
        if let Some(row) = row {
            let mut held = Held::new(row, devices);
            // 名前で引き当てたときも、分かっている ID は残す（次の一覧で別の ID の機器へ移らないように）。
            held.id = known_id.or(held.id);
            *self = Choice::Held(held);
        } else if matches!(self, Choice::Held(_)) {
            *self = Choice::Lost;
        }
        row
    }
}

/// 使い道を選び直した。出力先はいつも勧め直す。入力は、候補の種類（マイク・再生の音）が変わるときだけ勧め直す。
pub fn change_goal(from: Goal, to: Goal, input: &mut Choice, output: &mut Choice) {
    if from.purpose() != to.purpose() {
        *input = Choice::Unset;
    }
    *output = Choice::Unset;
}

/// 開始できないとき、何を選べば開始できるか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartNeed {
    /// マイクと出力先。
    Microphone,
    /// 再生元と出力先。
    Playback,
}

/// 音楽を聴くときは再生元、ほかはマイク。
pub fn start_need(goal: Goal) -> StartNeed {
    if goal == Goal::Music {
        StartNeed::Playback
    } else {
        StartNeed::Microphone
    }
}

/// 一覧から消えた機器。欄に今の選択がある側は含まない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicLost {
    /// 再生元だけ。
    Source,
    /// 出力先だけ。
    Output,
    /// 再生元と出力先。
    Both,
}

/// 手で選び直した直後は `choice` がまだ `Lost` なので、欄の選択を先に見る。選び直せば `None`。
pub fn music_lost(
    input: &Choice,
    input_selected: bool,
    output: &Choice,
    output_selected: bool,
) -> Option<MusicLost> {
    let source_lost = !input_selected && *input == Choice::Lost;
    let output_lost = !output_selected && *output == Choice::Lost;
    match (source_lost, output_lost) {
        (true, true) => Some(MusicLost::Both),
        (true, false) => Some(MusicLost::Source),
        (false, true) => Some(MusicLost::Output),
        (false, false) => None,
    }
}

/// 「音楽を聴く」で、開始する前に伝える音のつなぎ方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MusicGuide {
    /// VB-CABLE の録音側を選んでいる。値は、再生アプリの出力先にする名前。
    Cable(String),
    /// ほかの取り込み（VoiceMeeter・ステレオミキサーなど）。ケーブルの名前や接続は決めつけない。
    Unverified,
    /// 候補はあるが、まだ選んでいない。
    Pick,
    /// 候補が無い。
    NoSource,
    /// 選んでいた再生元が一覧から消えた。
    Lost,
}

/// `selected` は欄で今選んでいる再生元、`listed` は候補があるか。
/// 手で選び直した直後の `choice` はまだ `Lost` なので、欄の選択を先に見る。
pub fn music_guide(choice: &Choice, selected: Option<&Device>, listed: bool) -> MusicGuide {
    match selected {
        Some(device) => {
            cable_playback_name(&device.name).map_or(MusicGuide::Unverified, MusicGuide::Cable)
        }
        None if *choice == Choice::Lost => MusicGuide::Lost,
        None if listed => MusicGuide::Pick,
        None => MusicGuide::NoSource,
    }
}

/// 初回セットアップで使い道を変えたとき、設定フォルダ（ワークスペース）も切り替えるべきか。
/// まだ音声を始めておらず、別の切り替え中でなければ切り替える。
pub fn should_switch_workspace(
    first_run: bool,
    current: Purpose,
    goal: Goal,
    can_start: bool,
    switch_idle: bool,
) -> Option<Purpose> {
    let target = goal.purpose();
    (first_run && target != current && can_start && switch_idle).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, is_input: bool, is_default: bool) -> Device {
        Device {
            host: "WASAPI".into(),
            name: name.into(),
            label: None,
            id: Some(name.into()),
            is_input,
            is_default,
            channels: 2,
            rates: None,
            buffers: None,
        }
    }

    #[test]
    fn playback_captures_are_not_microphones() {
        let devices = [
            device("マイク (USB Audio)", true, true),
            device("CABLE Output (VB-Audio Virtual Cable)", true, false),
            device("Stereo Mix (Realtek)", true, false),
            device("ステレオ ミキサー", true, false),
            device("Speakers", false, true),
        ];
        let names = |goal| -> Vec<_> {
            inputs(goal, &devices)
                .iter()
                .map(|d| d.name.as_str())
                .collect()
        };
        assert_eq!(names(Goal::Obs), ["マイク (USB Audio)"]);
        // 音楽を聴くときは、逆に再生の音の取り込みだけを出す。
        assert_eq!(
            names(Goal::Music),
            [
                "CABLE Output (VB-Audio Virtual Cable)",
                "Stereo Mix (Realtek)",
                "ステレオ ミキサー"
            ]
        );
        assert_eq!(Goal::Music.purpose(), Purpose::Music);
        assert_eq!(Goal::Listen.purpose(), Purpose::Voice);
    }

    #[test]
    fn music_recommends_the_only_playback_input_and_the_default_speaker() {
        let cable = device("CABLE Output", true, false);
        let mix = device("Stereo Mix", true, false);
        assert_eq!(recommend_input(Goal::Music, &[&cable]), Some(0));
        assert_eq!(recommend_input(Goal::Music, &[&cable, &mix]), None);
        let speaker = device("Speakers", false, true);
        let cable_in = device("CABLE Input", false, false);
        assert_eq!(
            recommend_output(Goal::Music, &[&cable_in, &speaker]),
            Some(1)
        );
        let devices = [speaker.clone(), cable_in.clone()];
        let names = |goal| -> Vec<_> {
            outputs(goal, &devices)
                .iter()
                .map(|d| d.name.as_str())
                .collect()
        };
        assert_eq!(names(Goal::Music), ["Speakers"]);
        assert_eq!(names(Goal::Obs), ["Speakers", "CABLE Input"]);
        // 音楽を聴くときは声の送り先（接続の確認）を使わない。
        assert_eq!(crate::preparation::Usage::of_goal(Goal::Music), None);
    }

    #[test]
    fn microphone_is_recommended_only_when_clear() {
        let usb = device("USB Mic", true, false);
        let line = device("Line In", true, false);
        let headset = device("Headset Microphone", true, false);
        assert_eq!(recommend_microphone(&[&line, &usb]), Some(1));
        assert_eq!(recommend_microphone(&[&line]), Some(0));
        assert_eq!(recommend_microphone(&[&line, &line]), None);
        assert_eq!(recommend_microphone(&[&usb, &headset]), None);
        // 単語の途中の「mic」は数えない。
        let dynamic = device("Dynamics", true, false);
        assert_eq!(recommend_microphone(&[&dynamic, &line]), None);
    }

    #[test]
    fn output_follows_the_goal() {
        let speakers = device("Speakers", false, true);
        let cable = device("CABLE Input (VB-Audio Virtual Cable)", false, false);
        let outputs = [&speakers, &cable];
        assert_eq!(recommend_output(Goal::Obs, &outputs), Some(1));
        assert_eq!(recommend_output(Goal::Listen, &outputs), Some(0));
        let vm = device("Voicemeeter Input", false, false);
        assert_eq!(recommend_output(Goal::Chat, &[&cable, &vm]), None);
        let default_cable = device("CABLE Input", false, true);
        assert_eq!(recommend_output(Goal::Listen, &[&default_cable]), None);
    }

    #[test]
    fn mic_is_a_whole_word() {
        let devices = [
            device("Mic_In", true, false),
            device("USB Mic", true, false),
        ];
        let refs: Vec<&Device> = devices.iter().collect();
        assert_eq!(recommend_microphone(&refs), Some(1));
    }

    #[test]
    fn keeps_a_choice_that_is_still_listed() {
        let labels = vec!["A".to_owned(), "B".to_owned()];
        assert_eq!(keep_or(Some("B"), &labels, Some(0)), Some(1));
        assert_eq!(keep_or(Some("C"), &labels, Some(0)), Some(0));
        assert_eq!(keep_or(None, &labels, None), None);
    }

    #[test]
    fn first_run_switches_workspace_when_goal_crosses_purpose() {
        assert_eq!(
            should_switch_workspace(true, Purpose::Voice, Goal::Music, true, true),
            Some(Purpose::Music)
        );
        assert_eq!(
            should_switch_workspace(true, Purpose::Music, Goal::Obs, true, true),
            Some(Purpose::Voice)
        );
        assert_eq!(
            should_switch_workspace(true, Purpose::Music, Goal::Chat, true, true),
            Some(Purpose::Voice)
        );
        assert_eq!(
            should_switch_workspace(true, Purpose::Voice, Goal::Chat, true, true),
            None
        );
        assert_eq!(
            should_switch_workspace(false, Purpose::Voice, Goal::Music, true, true),
            None
        );
        assert_eq!(
            should_switch_workspace(true, Purpose::Voice, Goal::Music, false, true),
            None
        );
        assert_eq!(
            should_switch_workspace(true, Purpose::Voice, Goal::Music, true, false),
            None
        );
    }

    fn with_id(name: &str, id: Option<&str>) -> Device {
        Device {
            id: id.map(str::to_owned),
            ..device(name, true, false)
        }
    }

    /// `before` の `row` 行目を選んだ状態。
    fn held(before: &[Device], row: usize) -> Choice {
        let mut choice = Choice::default();
        choice.sync(Some(row), &before.iter().collect::<Vec<_>>());
        choice
    }

    fn refresh(choice: &mut Choice, after: &[Device], recommended: Option<usize>) -> Option<usize> {
        choice.refresh(&after.iter().collect::<Vec<_>>(), recommended)
    }

    #[test]
    fn a_refresh_keeps_only_the_same_device() {
        let (a1, a2, a3) = (
            with_id("A", Some("1")),
            with_id("A", Some("2")),
            with_id("A", Some("3")),
        );
        let (a, b) = (with_id("A", None), with_id("B", Some("9")));
        let renamed = with_id("New name", Some("1"));
        // （前の一覧、選んだ行、新しい一覧、選ばれる行）。勧めはいつも0行目。
        type Case<'a> = (&'a [&'a Device], usize, &'a [&'a Device], Option<usize>);
        let cases: [Case<'_>; 10] = [
            // 同じ ID なら、並びや名前が変わっても保つ。
            (&[&a1, &a2], 0, &[&a2, &a1], Some(1)),
            (&[&a1], 0, &[&b, &renamed], Some(1)),
            // 別の ID なら、同じ名前にも勧めにも移らない。
            (&[&a1], 0, &[&a3], None),
            (&[&a1, &a2], 0, &[&a2, &b], None),
            // どちらかに ID が無ければ、1台だけの名前で引き当てる。
            (&[&a], 0, &[&b, &a], Some(1)),
            (&[&a], 0, &[&b, &a1], Some(1)),
            (&[&a1], 0, &[&b, &a], Some(1)),
            // 同じ名前が並ぶ（前でも後でも）なら、名前では決めない。
            (&[&a], 0, &[&a, &a], None),
            (&[&a, &a], 1, &[&a], None),
            (&[&a1], 0, &[&a, &a3], None),
        ];
        for (n, (before, row, after, expected)) in cases.into_iter().enumerate() {
            let mut choice = Choice::default();
            choice.sync(Some(row), before);
            assert_eq!(choice.refresh(after, Some(0)), expected, "{n}");
        }
    }

    #[test]
    fn a_lost_choice_waits_for_a_manual_pick() {
        let (a, b) = (with_id("A", Some("1")), with_id("B", Some("2")));
        let mut choice = held(&[a.clone(), b.clone()], 0);
        // 一覧が空でも、ほかの機器だけになっても、元の機器が戻っても選ばない。
        for after in [vec![], vec![b.clone()], vec![a.clone(), b.clone()]] {
            assert_eq!(refresh(&mut choice, &after, Some(0)), None);
            choice.sync(None, &after.iter().collect::<Vec<_>>());
            assert_eq!(choice, Choice::Lost);
        }
        // 手で選べば、また保つ。
        choice.sync(Some(1), &[&a, &b]);
        assert_eq!(refresh(&mut choice, &[b, a], Some(1)), Some(0));
    }

    #[test]
    fn a_name_match_does_not_lead_to_another_id() {
        let mut choice = held(&[with_id("A", Some("1"))], 0);
        assert_eq!(refresh(&mut choice, &[with_id("A", None)], None), Some(0));
        // 選択が変わらなければ、取り込んでも分かっている ID を忘れない。
        choice.sync(Some(0), &[&with_id("A", None)]);
        let mut back = choice.clone();
        assert_eq!(
            refresh(&mut back, &[with_id("A", Some("1"))], None),
            Some(0)
        );
        assert_eq!(
            refresh(&mut choice, &[with_id("A", Some("2"))], Some(0)),
            None
        );
    }

    #[test]
    fn the_first_recommendation_waits_for_devices_and_then_stays() {
        let (a, b) = (with_id("A", Some("1")), with_id("B", Some("2")));
        let mut choice = Choice::default();
        assert_eq!(refresh(&mut choice, &[], None), None);
        // 候補が複数で迷う間も、まだ選べていないだけ。
        assert_eq!(refresh(&mut choice, &[a.clone(), b.clone()], None), None);
        assert_eq!(choice, Choice::Unset);
        assert_eq!(
            refresh(&mut choice, std::slice::from_ref(&a), Some(0)),
            Some(0)
        );
        // 一度選んだら、勧めが変わっても移らない。
        assert_eq!(refresh(&mut choice, &[b, a], Some(0)), Some(1));
    }

    #[test]
    fn changing_the_goal_recommends_again() {
        let a = with_id("A", Some("1"));
        let chosen = held(&[a], 0);
        for (from, to, input_kept) in [
            (Goal::Obs, Goal::Chat, true),
            (Goal::Chat, Goal::Listen, true),
            (Goal::Listen, Goal::Music, false),
            (Goal::Music, Goal::Obs, false),
        ] {
            for before in [chosen.clone(), Choice::Lost] {
                let (mut input, mut output) = (before.clone(), before.clone());
                change_goal(from, to, &mut input, &mut output);
                let expected = if input_kept { before } else { Choice::Unset };
                assert_eq!(input, expected, "{from:?} -> {to:?}");
                assert_eq!(output, Choice::Unset, "{from:?} -> {to:?}");
            }
        }
    }

    #[test]
    fn music_guide_follows_the_shown_source() {
        let cable = device("CABLE Output (VB-Audio Virtual Cable)", true, false);
        let cable_a = device("CABLE-A Output (VB-Audio Cable A) [48kHz]", true, false);
        let voicemeeter = device("Voicemeeter Out B1", true, false);
        let mix = device("Stereo Mix (Realtek)", true, false);
        let choices = [
            Choice::Unset,
            held(std::slice::from_ref(&cable), 0),
            Choice::Lost,
        ];
        for choice in &choices {
            // 欄に選択があれば、覚えている状態や候補の有無によらず、その機器で決まる。
            for (selected, expected) in [
                (&cable, MusicGuide::Cable("CABLE Input".into())),
                (&cable_a, MusicGuide::Cable("CABLE-A Input".into())),
                (&voicemeeter, MusicGuide::Unverified),
                (&mix, MusicGuide::Unverified),
            ] {
                for listed in [false, true] {
                    assert_eq!(
                        music_guide(choice, Some(selected), listed),
                        expected,
                        "{choice:?} {}",
                        selected.name
                    );
                }
            }
            // 選択が無ければ、消えたのか、まだ選んでいないのか、候補が無いのかを分ける。
            for (listed, unlost) in [(true, MusicGuide::Pick), (false, MusicGuide::NoSource)] {
                let expected = if *choice == Choice::Lost {
                    MusicGuide::Lost
                } else {
                    unlost
                };
                assert_eq!(music_guide(choice, None, listed), expected, "{choice:?}");
            }
        }
    }

    #[test]
    fn start_need_follows_the_goal() {
        assert_eq!(start_need(Goal::Music), StartNeed::Playback);
        for goal in [Goal::Obs, Goal::Chat, Goal::Listen] {
            assert_eq!(start_need(goal), StartNeed::Microphone, "{goal:?}");
        }
    }

    #[test]
    fn music_lost_names_only_the_sides_still_missing() {
        let kept = held(&[device("Speakers", false, true)], 0);
        let unset = Choice::Unset;
        let lost = Choice::Lost;
        // （再生元の状態、再生元を選んでいるか、出力先の状態、出力先を選んでいるか、案内）。
        let cases = [
            (&lost, false, &kept, true, Some(MusicLost::Source)),
            (&kept, true, &lost, false, Some(MusicLost::Output)),
            (&lost, false, &lost, false, Some(MusicLost::Both)),
            (&unset, false, &lost, false, Some(MusicLost::Output)),
            // 選び直した直後は状態が Lost のままでも、欄にあればその側は消える。
            (&lost, true, &lost, false, Some(MusicLost::Output)),
            (&lost, false, &lost, true, Some(MusicLost::Source)),
            (&lost, true, &lost, true, None),
            (&kept, true, &kept, true, None),
            (&unset, false, &unset, false, None),
            (&kept, false, &unset, false, None),
        ];
        for (n, (input, input_selected, output, output_selected, expected)) in
            cases.into_iter().enumerate()
        {
            assert_eq!(
                music_lost(input, input_selected, output, output_selected),
                expected,
                "{n}"
            );
        }
    }
}

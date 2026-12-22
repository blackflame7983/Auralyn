//! 音楽鑑賞の「目的からつなぐ」：聴きたいアプリの候補の並びと、おすすめのつなぎ方の始め方。

use auralyn_core::route_eval::{
    is_sounding, DiagnosticCode, RouteCandidate, RouteKind, SourceGoal,
};
use auralyn_core::routing::{app_label, is_ambient_app, ActiveAppSession, EndpointId};

use crate::connect::{Device, DevicesState, Input, Output, Purpose, Routing, StartWith};
use crate::mix::App;

/// 一度に出す候補の数。選んだアプリは、これを超えても出す。
const SHOWN: usize = 6;

/// 「何を聴きたいですか？」に出す1つのアプリ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceChoice {
    pub key: String,
    /// 表示名。
    pub name: String,
    pub sounding: bool,
}

/// 聴きたいアプリの候補。並びは [`SourceChoices::rearrange`] を頼んだときだけ替える
/// （数秒おきの観測で替えると、押す直前に札が動く）。
#[derive(Clone, Debug, Default)]
pub struct SourceChoices {
    items: Vec<SourceChoice>,
    arranged: bool,
}

impl SourceChoices {
    /// 次の観測で並べ直す。
    pub fn rearrange(&mut self) {
        self.arranged = false;
    }

    /// 観測を取り込む。新しいアプリは末尾へ足し、消えたアプリは外す。
    /// `selected`（選んでいるアプリのキー）は、音を止めて一覧から消えても残す。
    pub fn observe(&mut self, sessions: &[ActiveAppSession], selected: Option<&str>) {
        let mut seen: Vec<SourceChoice> = Vec::new();
        for session in sessions {
            let sounding = is_sounding(session);
            match seen.iter_mut().find(|choice| choice.key == session.app_key) {
                Some(choice) => choice.sounding |= sounding,
                None => seen.push(SourceChoice {
                    key: session.app_key.clone(),
                    name: app_label(&session.name).to_string(),
                    sounding,
                }),
            }
        }
        for choice in &mut self.items {
            choice.sounding = false;
        }
        self.items.retain(|choice| {
            Some(choice.key.as_str()) == selected || seen.iter().any(|now| now.key == choice.key)
        });
        let mut added = Vec::new();
        for now in seen {
            match self.items.iter_mut().find(|choice| choice.key == now.key) {
                Some(choice) => *choice = now,
                None => added.push(now),
            }
        }
        arrange(&mut added);
        self.items.append(&mut added);
        if !self.arranged {
            arrange(&mut self.items);
            self.arranged = true;
        }
    }

    /// 出す候補。
    pub fn shown<'a>(
        &'a self,
        selected: Option<&'a str>,
    ) -> impl Iterator<Item = &'a SourceChoice> {
        self.items
            .iter()
            .enumerate()
            .filter(move |(row, choice)| *row < SHOWN || Some(choice.key.as_str()) == selected)
            .map(|(_, choice)| choice)
    }
}

/// 鳴っているもの、名前の順。壁紙のアプリは最後。
fn arrange(choices: &mut [SourceChoice]) {
    choices.sort_by_cached_key(|choice| {
        (
            is_ambient_app(&choice.name),
            !choice.sounding,
            choice.name.to_lowercase(),
            choice.key.clone(),
        )
    });
}

/// おすすめのつなぎ方の始め方。
#[derive(Clone, Debug, PartialEq)]
pub enum CandidateStart {
    /// このまま始められる。
    Ready(StartWith),
    /// 決まらない項目があるので、接続の欄で続ける。
    Manual(ManualStart),
    /// 今は始められない。
    Blocked(BlockedStart),
}

/// 接続の欄へ渡す、決まっている項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManualStart {
    /// アプリの音声。`key` のアプリは、起動中のアプリの一覧が届いてから選ぶ。
    App { key: String, output: Device },
    /// Voicemeeter の Insert。入力のチャンネルが決まらない。
    Insert { driver: Device },
}

/// おすすめを始められない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockedStart {
    DevicesLoading,
    DeviceNotListed {
        name: String,
    },
    VoicemeeterNotRunning,
    CableLoop,
    /// バッファの大きさを試している間。
    BufferTrial,
}

/// おすすめの候補を、機器の一覧と照らして始め方に直す。
/// 同じ名前の別の機器や、分からないチャンネルを推測で選ばない。
pub fn candidate_start(
    candidate: &RouteCandidate,
    source: &SourceGoal,
    devices: &[Device],
    state: DevicesState,
) -> CandidateStart {
    resolve(candidate, source, devices, state).unwrap_or_else(CandidateStart::Blocked)
}

fn resolve(
    candidate: &RouteCandidate,
    source: &SourceGoal,
    devices: &[Device],
    state: DevicesState,
) -> Result<CandidateStart, BlockedStart> {
    let find = |id: Option<&EndpointId>, name: Option<&str>, is_input: bool| {
        find_device(devices, &candidate.host, id, name, is_input).ok_or_else(|| {
            if state == DevicesState::Loading {
                BlockedStart::DevicesLoading
            } else {
                BlockedStart::DeviceNotListed {
                    name: name.unwrap_or(&candidate.host).to_string(),
                }
            }
        })
    };
    let output = || {
        find(
            candidate.output_id.as_ref(),
            candidate.output_name.as_deref(),
            false,
        )
    };
    let start = |input: Device, output: Device, routing: Routing| StartWith {
        input: Input::Device(input),
        purpose: Purpose::Music,
        output,
        sample_rate: None,
        buffer_size: None,
        routing,
    };
    match candidate.kind {
        RouteKind::VoicemeeterInsertAsio => {
            if candidate
                .checklist
                .iter()
                .any(|issue| issue.code == DiagnosticCode::VoicemeeterNotRunning)
            {
                return Err(BlockedStart::VoicemeeterNotRunning);
            }
            // ASIO はドライバーの名前が ID を兼ねる。
            let driver = find(None, candidate.input_name.as_deref(), true)?;
            let Some(pair) = candidate.suggested_channels else {
                return Ok(CandidateStart::Manual(ManualStart::Insert { driver }));
            };
            let routing = Routing {
                input: Some(pair.map(|channel| usize::from(channel.saturating_sub(1)))),
                output: Output::Insert,
            };
            Ok(CandidateStart::Ready(start(
                driver.clone(),
                driver,
                routing,
            )))
        }
        RouteKind::VbCableWasapi => {
            let input = find(
                candidate.input_id.as_ref(),
                candidate.input_name.as_deref(),
                true,
            )?;
            let start = start(input, output()?, Routing::default());
            if start.cable_loop() {
                Err(BlockedStart::CableLoop)
            } else {
                Ok(CandidateStart::Ready(start))
            }
        }
        RouteKind::ProcessLoopbackWasapi => Ok(CandidateStart::Manual(ManualStart::App {
            key: match source {
                SourceGoal::App { app_key, .. } => app_key.clone(),
                // この候補はアプリを選んだときだけ出る。空のキーはどのアプリにも合わない。
                SourceGoal::SystemBus => String::new(),
            },
            output: output()?,
        })),
    }
}

/// 指定 ID があるときは ID で厳密に照合し、同名別機器への暗黙フォールバックを行わない。
fn find_device(
    devices: &[Device],
    host: &str,
    id: Option<&EndpointId>,
    name: Option<&str>,
    is_input: bool,
) -> Option<Device> {
    devices
        .iter()
        .filter(|device| device.is_input == is_input && device.host.eq_ignore_ascii_case(host))
        .find(|device| match id {
            Some(id) => device
                .id
                .as_deref()
                .is_some_and(|raw| EndpointId::from_device_id(raw, Some(&device.host)) == *id),
            None => name.is_some_and(|name| device.name.eq_ignore_ascii_case(name)),
        })
        .cloned()
}

/// 接続の欄へ引き継いだアプリ（キー）。起動中のアプリの一覧はあとから届くので、原音の出力先まで決まるか、
/// 欄を手で変えるまで待つ。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingApp(Option<String>);

impl PendingApp {
    pub fn wait(&mut self, key: String) {
        self.0 = Some(key);
    }

    /// 欄を手で変えた・別の接続を始めた。あとから届く一覧で選択を替えない。
    pub fn forget(&mut self) {
        self.0 = None;
    }

    pub fn waiting(&self) -> bool {
        self.0.is_some()
    }

    /// 一覧で選ぶアプリと、その原音の出力先の位置。待っていなければ `None`。
    /// 見つからないか、候補が2つ以上ある項目は選ばずに待ち続ける。
    pub fn resolve(&mut self, apps: &[App]) -> Option<(Option<usize>, Option<usize>)> {
        let key = self.0.as_deref()?;
        let mut same = (0..apps.len()).filter(|&row| apps[row].key == key);
        let app = same.next().filter(|_| same.next().is_none());
        let route = app.filter(|&row| apps[row].routes.len() == 1).map(|_| 0);
        if route.is_some() {
            self.0 = None;
        }
        Some((app, route))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::Route;
    use auralyn_core::route_eval::{
        evaluate_listening_routes, OutputGoal, RouteGoal, ACTIVE_PEAK_THRESHOLD,
    };
    use auralyn_core::routing::{
        classify_device_kind, EndpointDirection, EndpointState, EnvironmentEndpoint,
        EnvironmentSnapshot, PeakReading, VoicemeeterStatus,
    };

    const LOUD: f32 = ACTIVE_PEAK_THRESHOLD * 10.0;

    fn session(name: &str, peak: f32) -> ActiveAppSession {
        ActiveAppSession {
            app_key: format!("key:{name}"),
            name: name.into(),
            endpoint_id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{spk}"),
            endpoint_name: "Speakers".into(),
            endpoint_muted: Some(false),
            session_muted: Some(false),
            peak: PeakReading::Measured { peak },
        }
    }

    fn names(choices: &SourceChoices, selected: Option<&str>) -> Vec<String> {
        choices
            .shown(selected)
            .map(|choice| choice.name.clone())
            .collect()
    }

    #[test]
    fn choices_put_sounding_apps_first_and_wallpaper_last() {
        let mut muted = session("alpha.exe", LOUD);
        muted.session_muted = Some(true);
        let mut choices = SourceChoices::default();
        choices.observe(
            &[
                session("wallpaper64.exe", LOUD),
                session("chrome.exe", 0.0),
                muted,
                session("Spotify.exe", LOUD),
            ],
            None,
        );
        assert_eq!(
            names(&choices, None),
            ["Spotify", "alpha", "chrome", "wallpaper64"]
        );
    }

    #[test]
    fn polling_updates_marks_without_moving_choices() {
        let mut choices = SourceChoices::default();
        choices.observe(
            &[session("chrome.exe", LOUD), session("Spotify.exe", 0.0)],
            None,
        );
        assert_eq!(names(&choices, None), ["chrome", "Spotify"]);

        // 曲間と再生の再開、新しいアプリが来ても、並びは替わらない。
        choices.observe(
            &[
                session("Amazon Music.exe", LOUD),
                session("chrome.exe", 0.0),
                session("Spotify.exe", LOUD),
            ],
            None,
        );
        assert_eq!(names(&choices, None), ["chrome", "Spotify", "Amazon Music"]);
        let sounding: Vec<bool> = choices.shown(None).map(|choice| choice.sounding).collect();
        assert_eq!(sounding, [false, true, true]);

        // 消えたアプリは外し、並べ直しを頼んだら次の観測で並べ直す。
        let now = [
            session("Amazon Music.exe", LOUD),
            session("Spotify.exe", 0.0),
        ];
        choices.observe(&now, None);
        assert_eq!(names(&choices, None), ["Spotify", "Amazon Music"]);
        choices.rearrange();
        assert_eq!(names(&choices, None), ["Spotify", "Amazon Music"]);
        choices.observe(&now, None);
        assert_eq!(names(&choices, None), ["Amazon Music", "Spotify"]);
    }

    #[test]
    fn one_app_on_several_outputs_is_one_choice() {
        let mut elsewhere = session("chrome.exe", LOUD);
        elsewhere.endpoint_id = EndpointId::from_raw_mmdevice_id("{0.0.0}.{cable}");
        let mut choices = SourceChoices::default();
        choices.observe(&[session("chrome.exe", 0.0), elsewhere], None);
        assert_eq!(
            choices.shown(None).cloned().collect::<Vec<_>>(),
            [SourceChoice {
                key: "key:chrome.exe".into(),
                name: "chrome".into(),
                sounding: true,
            }]
        );
    }

    #[test]
    fn the_selected_app_is_never_dropped() {
        let mut sessions: Vec<_> = (0..SHOWN + 2)
            .map(|n| session(&format!("app{n}.exe"), LOUD))
            .collect();
        let mut choices = SourceChoices::default();
        choices.observe(&sessions, None);
        assert_eq!(names(&choices, None).len(), SHOWN);

        let selected = Some("key:app7.exe");
        assert_eq!(names(&choices, selected).last().unwrap(), "app7");
        // 音を止めて一覧から消えても残り、鳴っている印は消える。
        sessions.pop();
        choices.observe(&sessions, selected);
        let last = choices.shown(selected).last().unwrap();
        assert_eq!((last.name.as_str(), last.sounding), ("app7", false));
        choices.observe(&sessions, None);
        assert!(!names(&choices, None).contains(&"app7".to_string()));
    }

    fn device(host: &str, id: &str, name: &str, is_input: bool) -> Device {
        Device {
            host: host.into(),
            id: Some(id.into()),
            name: name.into(),
            label: None,
            is_input,
            is_default: false,
            channels: 0,
            rates: None,
            buffers: None,
        }
    }

    const INSERT: &str = "Voicemeeter Insert Virtual ASIO";
    const CABLE: &str = "CABLE Output (VB-Audio Virtual Cable)";
    const DAC: &str = "TOPPING USB Audio Device";

    fn devices() -> Vec<Device> {
        vec![
            device("ASIO", "asio-insert", INSERT, true),
            device("ASIO", "asio-insert", INSERT, false),
            device("WASAPI", "wasapi:{0.0.1}.{cable}", CABLE, true),
            device("WASAPI", "wasapi:{0.0.0}.{dac}", DAC, false),
        ]
    }

    fn endpoint(id: &str, name: &str, direction: EndpointDirection) -> EnvironmentEndpoint {
        EnvironmentEndpoint {
            id: EndpointId::from_raw_mmdevice_id(id),
            name: name.into(),
            direction,
            state: EndpointState::Active,
            kind: classify_device_kind(name, None),
            mix_format_sample_rate_hz: Some(48_000),
            is_default: name == DAC,
            is_default_communications: false,
            endpoint_muted: Some(false),
            peak: PeakReading::Unverified,
        }
    }

    fn dac() -> EnvironmentEndpoint {
        endpoint("{0.0.0}.{dac}", DAC, EndpointDirection::Render)
    }

    fn voicemeeter(running: bool, edition: &str) -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            endpoints: vec![dac()],
            asio_drivers: vec![INSERT.into()],
            voicemeeter: VoicemeeterStatus {
                installed_driver: true,
                running,
                edition_hint: Some(edition.into()),
            },
            ..Default::default()
        }
    }

    fn app_goal() -> SourceGoal {
        SourceGoal::App {
            app_key: "key:Spotify.exe".into(),
            app_name: "Spotify".into(),
        }
    }

    /// 画面と同じ順で、観測からおすすめを作って始め方に直す。
    fn recommend(
        snapshot: &EnvironmentSnapshot,
        source: SourceGoal,
        devices: &[Device],
        state: DevicesState,
    ) -> CandidateStart {
        let goal = RouteGoal {
            source,
            output: OutputGoal::CurrentActiveOutput,
            target_sample_rate_hz: Some(48_000),
        };
        let plan = evaluate_listening_routes(snapshot, &goal);
        candidate_start(
            &plan.recommended.expect("おすすめがある"),
            &goal.source,
            devices,
            state,
        )
    }

    #[test]
    fn app_audio_continues_in_the_form_with_the_known_items() {
        let spare = endpoint("{0.0.0}.{hdmi}", "HDMI", EndpointDirection::Render);
        let snapshot = EnvironmentSnapshot {
            endpoints: vec![dac(), spare],
            ..Default::default()
        };
        assert_eq!(
            recommend(&snapshot, app_goal(), &devices(), DevicesState::Ready),
            CandidateStart::Manual(ManualStart::App {
                key: "key:Spotify.exe".into(),
                output: devices()[3].clone(),
            })
        );
    }

    #[test]
    fn voicemeeter_starts_only_with_a_known_channel_pair() {
        let start = |snapshot| {
            recommend(
                &snapshot,
                SourceGoal::SystemBus,
                &devices(),
                DevicesState::Ready,
            )
        };
        assert_eq!(
            start(voicemeeter(true, "Potato")),
            CandidateStart::Manual(ManualStart::Insert {
                driver: devices()[0].clone(),
            })
        );
        let CandidateStart::Ready(banana) = start(voicemeeter(true, "Banana")) else {
            panic!("Banana はチャンネルが分かる");
        };
        assert_eq!(
            banana.routing,
            Routing {
                input: Some([6, 7]),
                output: Output::Insert,
            }
        );
        for edition in ["Banana", "Potato"] {
            assert_eq!(
                start(voicemeeter(false, edition)),
                CandidateStart::Blocked(BlockedStart::VoicemeeterNotRunning)
            );
        }
    }

    #[test]
    fn a_device_missing_from_the_list_blocks_with_its_name() {
        let snapshot = EnvironmentSnapshot {
            endpoints: vec![
                dac(),
                endpoint("{0.0.1}.{cable}", CABLE, EndpointDirection::Capture),
            ],
            ..Default::default()
        };
        let start =
            |devices: &[Device], state| recommend(&snapshot, SourceGoal::SystemBus, devices, state);
        assert!(matches!(
            start(&devices(), DevicesState::Ready),
            CandidateStart::Ready(_)
        ));
        assert_eq!(
            start(&[], DevicesState::Loading),
            CandidateStart::Blocked(BlockedStart::DevicesLoading)
        );
        // 名前が同じでも ID が違う機器は、別の機器として扱う。
        let mut twin = devices();
        twin[2].id = Some("wasapi:{0.0.1}.{other}".into());
        for state in [DevicesState::Ready, DevicesState::Failed] {
            assert_eq!(
                start(&twin, state),
                CandidateStart::Blocked(BlockedStart::DeviceNotListed { name: CABLE.into() })
            );
        }
    }

    fn app(id: &str, key: &str, routes: &[&str]) -> App {
        App {
            id: id.into(),
            key: key.into(),
            name: "Spotify".into(),
            routes: routes
                .iter()
                .map(|route| Route {
                    id: (*route).into(),
                    name: (*route).into(),
                    muted: true,
                })
                .collect(),
        }
    }

    #[test]
    fn a_handed_over_app_waits_for_the_list_and_is_selected_once() {
        let mut pending = PendingApp::default();
        let list = [app("1", "other", &["cable"]), app("2", "key", &["cable"])];
        assert_eq!(pending.resolve(&list), None);

        pending.wait("key".into());
        // 一覧が届く前と、アプリが無い一覧では選ばずに待つ。
        assert_eq!(pending.resolve(&[]), Some((None, None)));
        assert_eq!(pending.resolve(&list[..1]), Some((None, None)));
        assert!(pending.waiting());
        assert_eq!(pending.resolve(&list), Some((Some(1), Some(0))));
        assert!(!pending.waiting());
        assert_eq!(pending.resolve(&list), None);

        // 届く前に欄を手で変えたら、届いても選ばない。
        pending.wait("key".into());
        pending.forget();
        assert_eq!(pending.resolve(&list), None);
    }

    #[test]
    fn a_handed_over_app_is_not_guessed_when_ambiguous() {
        let mut pending = PendingApp::default();
        pending.wait("key".into());
        // 原音の出力先が2つあれば、アプリだけを選ぶ。
        assert_eq!(
            pending.resolve(&[app("2", "key", &["cable", "hdmi"])]),
            Some((Some(0), None))
        );
        let twins = [app("2", "key", &["cable"]), app("3", "key", &["cable"])];
        assert_eq!(pending.resolve(&twins), Some((None, None)));
        assert!(pending.waiting());
    }
}

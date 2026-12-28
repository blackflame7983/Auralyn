//! 音づくりの画面：ノイズ低減（ON/OFF・弱／強・抑制の強さ・声を守る）と「声を整える」（ON/OFF・種類・整え具合、歌向けは3つの値）と残響と歯擦音の抑制。
//! 値の読み方は `auralyn-ui-model` の `sound`。変えるたびにエンジンへ送り、エンジンが受け付けた結果で描き直す。
//! 「大きな音を抑える」と「配信用 true-peak 制限」は `limiter`。周囲の音の測定は `measure`。
//! 操作の右の列（1列に折り返すと上、`part::beside`）に、その処理がいま下げている量（いまの効き）を出す。読みは `auralyn-ui-model` の `chain`。

use std::time::Instant;

use auralyn_ui_model::chain::{self, Guard, Reductions};
use auralyn_ui_model::peak::{self, Limit};
use auralyn_ui_model::sound::{self, Change, Knob, NoiseMode, Preset, Sound};
use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::Switch;
use crate::engine::Command;
use crate::i18n::{core, core_with, keys, Lang};
use crate::limiter::LimiterPanel;
use crate::measure::MeasurePanel;
use crate::part::{
    note, paragraphs, percent, segment, shift, tenth, whole, with_hint, Card, Fold, Level,
    OnCommand,
};

const NOISE_MODES: [(NoiseMode, &str); 2] = [
    (NoiseMode::Low, keys::NOISE_LOW),
    (NoiseMode::High, keys::NOISE_HIGH),
];
const ADAPTIVE_MODES: [(NoiseMode, &str); 2] = [
    (NoiseMode::Measured, keys::NOISE_MEASURED),
    (NoiseMode::Venue, keys::NOISE_VENUE),
];
const PRESETS: [(Preset, &str); 4] = [
    (Preset::Broadcast, keys::PRESET_BROADCAST),
    (Preset::Warm, keys::PRESET_WARM),
    (Preset::Bright, keys::PRESET_BRIGHT),
    (Preset::Singing, keys::SINGING_PRESET),
];

/// 音づくりの中の行き先（左のレールの子）。1つずつ1画面に出す。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Part {
    #[default]
    Noise,
    Voice,
    Peak,
    Modes,
    Check,
}

impl Part {
    pub const ALL: [Part; 5] = [
        Part::Noise,
        Part::Voice,
        Part::Peak,
        Part::Modes,
        Part::Check,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Noise => keys::NOISE,
            Part::Voice => keys::EFFECTS,
            Part::Peak => keys::PEAK_TITLE,
            Part::Modes => keys::MODES_TITLE,
            Part::Check => keys::VOICE_TITLE,
        }
    }
}

/// 音楽鑑賞の「エフェクト」の中の行き先（左のレールの子）。声向けの区切り（[`Part`]）とは並びも中身も違う。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectPart {
    #[default]
    Vst,
    Presets,
    Peak,
}

impl EffectPart {
    pub const ALL: [EffectPart; 3] = [EffectPart::Vst, EffectPart::Presets, EffectPart::Peak];

    pub fn label(self) -> &'static str {
        match self {
            EffectPart::Vst => keys::RAIL_VST,
            EffectPart::Presets => keys::MODES_TITLE,
            EffectPart::Peak => keys::PEAK_TITLE,
        }
    }

    /// 音づくりの区切りへ向かう操作（帯のプリセットの札など）の、音楽鑑賞での行き先。
    /// 声向けの区切りには、対応する行き先が無い。
    pub fn of(part: Part) -> Option<Self> {
        match part {
            Part::Modes => Some(EffectPart::Presets),
            Part::Peak => Some(EffectPart::Peak),
            Part::Noise | Part::Voice | Part::Check => None,
        }
    }
}

/// 「いまの効き」を出す画面の状況。
#[derive(Clone, Copy)]
pub struct EffectScreen {
    pub part: Part,
    /// 音楽鑑賞（配信用の出力が無い）。
    pub music: bool,
    /// 音声が動いている。
    pub running: bool,
}

/// 音楽鑑賞の「大きな音を抑える」へ渡す画面の状態。
pub struct MusicPeakView<'a> {
    pub locked: bool,
    pub running: bool,
    pub reduction: Option<peak::Reduction>,
    pub reductions: &'a Reductions,
    pub now: Instant,
}

pub struct SoundPage {
    /// エンジンから読んだ今の設定。まだ読めていなければ `None`（操作させない）。
    current: Option<Sound>,
    /// 整え具合（0〜100）。動かしている間は送るだけ、離したら保存する（`MainView` が購読する）。
    pub amount: Level,
    /// 抑制の強さ（25〜125）。
    pub strength: Level,
    /// 歌向け・残響・歯擦音のスライダー（`Knob::ALL` の順）。
    pub knobs: [Level; 7],
    /// 大きな音を抑える（ピーク保護）と、配信用 true-peak 制限。
    pub peak: LimiterPanel,
    pub true_peak: LimiterPanel,
    /// 周囲の音の測定。
    pub measure: MeasurePanel,
    /// 残響と歯擦音の区画は、普段は畳んで ON/OFF だけを出す。
    reverb_fold: Fold,
    deesser_fold: Fold,
}

impl SoundPage {
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        Self {
            current: None,
            amount: Level::new(cx, (0., 100., 1.), sound::DEFAULT_AMOUNT * 100.0),
            strength: Level::new(cx, (25., 125., 5.), sound::DEFAULT_STRENGTH * 100.0),
            knobs: Knob::ALL.map(|knob| Level::new(cx, knob.range(), knob.default_shown())),
            peak: LimiterPanel::new(Limit::Sample, cx),
            true_peak: LimiterPanel::new(Limit::TruePeak, cx),
            measure: MeasurePanel::default(),
            reverb_fold: Fold::default(),
            deesser_fold: Fold::default(),
        }
    }

    pub fn set(&mut self, sound: Sound, window: &mut Window, cx: &mut App) {
        self.current = Some(sound);
        self.amount.sync(sound::percent(sound.amount), window, cx);
        self.strength
            .sync(sound::strength_percent(sound.strength), window, cx);
        for (knob, level) in Knob::ALL.iter().zip(&self.knobs) {
            level.sync(knob.shown(&sound), window, cx);
        }
    }

    /// つまみの1行。
    fn knob(&self, knob: Knob, on: bool, lang: Lang) -> impl IntoElement {
        let (label, named, show): (&'static str, Option<&'static str>, fn(f32) -> String) =
            match knob {
                Knob::LowCut => (keys::SINGING_LOW_CUT, None, whole),
                Knob::Dynamics => (keys::SINGING_DYNAMICS, None, whole),
                Knob::Brightness => (keys::SINGING_BRIGHTNESS, None, tenth),
                Knob::ReverbMix => (keys::REVERB_MIX, None, whole),
                Knob::ReverbDecay => (keys::REVERB_DECAY, None, tenth),
                Knob::ReverbDamping => (keys::REVERB_DAMPING, None, whole),
                Knob::DeEsser => (keys::DEESSER_AMOUNT, Some(keys::DEESSER), percent),
            };
        let name = match named {
            Some(card) => format!("{} {}", core(lang, card), core(lang, label)),
            None => core(lang, label).to_owned(),
        };
        // `knobs` は `Knob::ALL` の順（宣言の順と同じ）。
        self.knobs[knob as usize]
            .row(lang, name, show)
            .label(core(lang, label))
            .held(!on)
    }

    /// ノイズ低減・声を整える・大きな音を抑えるの ON/OFF。まだ読めていない段は `None`（OFF と見せずに「—」）。
    pub fn stages_on(&self) -> [Option<bool>; 3] {
        [
            self.current.map(|sound| sound.noise_on),
            self.current.map(|sound| sound.effects_on),
            self.peak.enabled(),
        ]
    }

    /// 大きな音を抑えるの、いま読めている ON/OFF。読み直しに失敗している間は `None`（`stages_on` は前の値を残す）。
    pub fn peak_reading(&self) -> Option<bool> {
        self.peak.reading().map(|peak| peak.enabled)
    }

    /// ノイズ低減と声を守るが ON か（エンジンが話している間に抑制を弱める条件の設定の側、`chain::guard`）。
    pub fn guards_voice(&self) -> bool {
        self.current
            .is_some_and(|sound| sound.noise_on && sound.voice_guard)
    }

    pub fn limiter(&mut self, limit: Limit) -> &mut LimiterPanel {
        match limit {
            Limit::Sample => &mut self.peak,
            Limit::TruePeak => &mut self.true_peak,
        }
    }

    /// 測定の欄を出しているか（ノイズ低減が測定値・会場のとき）。出している間は 500ms ごとに読み直す。
    /// 測定は、音量・チャンネルの変更や期限でも古くなるので、測っている間だけ読むのでは足りない。
    pub fn shows_measurement(&self) -> bool {
        self.current.is_some_and(|sound| {
            matches!(
                sound.noise_mode,
                Some(NoiseMode::Measured | NoiseMode::Venue)
            )
        })
    }

    /// ON/OFF のある子（ノイズ低減・声を整える）だけの補足。操作と「いまの効き」の2列の上に置き、
    /// 2列の上端をそろえる（操作の列の中に置くと、その分だけ操作の区画が効きの区画より下がる）。
    pub fn render_lead(&self, lang: Lang, part: Part) -> Option<impl IntoElement> {
        (self.current.is_some() && matches!(part, Part::Noise | Part::Voice)).then(|| {
            div()
                .text_sm()
                .text_color(color::muted())
                .child(core(lang, keys::OFF_UNTIL_ON))
        })
    }

    /// `locked` は操作ロック中（制限を変えさせない）。`reduction` は `render_effect` に渡すものと同じ（`peak::reduction`）。
    pub fn render(
        &self,
        lang: Lang,
        part: Part,
        music: bool,
        locked: bool,
        reduction: Option<peak::Reduction>,
        send: OnCommand,
    ) -> impl IntoElement {
        let Some(current) = self.current else {
            let key = if music {
                keys::SOUND_UNREAD_MUSIC
            } else {
                keys::SOUND_UNREAD
            };
            return div()
                .text_sm()
                .text_color(color::muted())
                .child(core(lang, key));
        };
        let set = {
            let send = send.clone();
            move |change: Change, cx: &mut App| send(Command::SetSound(change), cx)
        };
        crate::part::stack()
            .when(part == Part::Noise, |this| {
                this.child(section(
                    lang,
                    IconName::Wind,
                    None,
                    keys::NOISE,
                    &[keys::NOISE_LEAD, keys::NOISE_MIX],
                    Switch::new("noise-on")
                        .checked(current.noise_on)
                        .accessibility_label(core(lang, keys::NOISE))
                        .disabled(current.noise_mode.is_none())
                        .on_click({
                            let set = set.clone();
                            move |on, _, cx| set(Change::NoiseOn(*on), cx)
                        }),
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            segment("noise-mode", lang, &NOISE_MODES, current.noise_mode, {
                                let set = set.clone();
                                move |mode, _, cx| set(Change::NoiseMode(mode), cx)
                            })
                            .held(!current.noise_on),
                        )
                        .when(current.noise_mode.is_none(), |this| {
                            this.child(note(core(lang, keys::NOISE_MODE_FIRST)))
                        })
                        .when_some(
                            current.noise_mode.and_then(|mode| match mode {
                                NoiseMode::Measured => Some(keys::NOISE_MEASURED),
                                NoiseMode::Venue => Some(keys::NOISE_VENUE),
                                NoiseMode::Low | NoiseMode::High => None,
                            }),
                            |this, mode| {
                                this.child(note(core_with(
                                    lang,
                                    keys::NOISE_ADVANCED,
                                    &[("mode", &core(lang, mode))],
                                )))
                            },
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .pt_3()
                                .border_t_1()
                                .border_color(color::border())
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(core(lang, keys::NOISE_DETAILS)),
                                )
                                .child(div().text_sm().child(core(lang, keys::NOISE_ADAPTIVE)))
                                .child(
                                    segment(
                                        "noise-adaptive",
                                        lang,
                                        &ADAPTIVE_MODES,
                                        current.noise_mode,
                                        {
                                            let set = set.clone();
                                            move |mode, _, cx| set(Change::NoiseMode(mode), cx)
                                        },
                                    )
                                    .held(!current.noise_on),
                                )
                                .when_some(
                                    current.noise_mode.and_then(|mode| match mode {
                                        NoiseMode::Measured => Some(keys::NOISE_MEASURED_MEANS),
                                        NoiseMode::Venue => Some(keys::NOISE_VENUE_MEANS),
                                        NoiseMode::Low | NoiseMode::High => None,
                                    }),
                                    |this, means| {
                                        this.child(shift(
                                            SharedString::new_static(means).into(),
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(note(core(lang, means)))
                                                .child(self.measure.render(
                                                    lang,
                                                    current.noise_mode == Some(NoiseMode::Venue),
                                                    send.clone(),
                                                )),
                                        ))
                                    },
                                )
                                .child(
                                    self.strength
                                        .row(lang, core(lang, keys::STRENGTH_NAMED), percent)
                                        .label(core(lang, keys::STRENGTH))
                                        .held(!current.noise_on)
                                        .disabled(current.noise_mode.is_none()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            with_hint(
                                                "voice-guard-hint",
                                                lang,
                                                core(lang, keys::VOICE_GUARD_MEANS),
                                                core(lang, keys::VOICE_GUARD),
                                            )
                                            .text_sm(),
                                        )
                                        .child(
                                            Switch::new("voice-guard")
                                                .checked(current.voice_guard)
                                                .accessibility_label(core(lang, keys::VOICE_GUARD))
                                                .disabled(current.noise_mode.is_none())
                                                .on_click({
                                                    let set = set.clone();
                                                    move |on, _, cx| {
                                                        set(Change::VoiceGuard(*on), cx)
                                                    }
                                                }),
                                        ),
                                ),
                        ),
                ))
            })
            .when(part == Part::Voice, |this| {
                this.child(section(
                    lang,
                    IconName::WandSparkles,
                    None,
                    keys::EFFECTS,
                    &[keys::EFFECTS_LEAD, keys::EFFECTS_AMOUNT_MEANS],
                    Switch::new("effects-on")
                        .checked(current.effects_on)
                        .accessibility_label(core(lang, keys::EFFECTS))
                        .on_click({
                            let set = set.clone();
                            move |on, _, cx| set(Change::EffectsOn(*on), cx)
                        }),
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            segment("effects-preset", lang, &PRESETS, current.preset, {
                                let set = set.clone();
                                move |preset, _, cx| set(Change::Preset(preset), cx)
                            })
                            .held(!current.effects_on),
                        )
                        .child({
                            let singing = current.preset == Some(Preset::Singing);
                            shift(
                                ElementId::NamedInteger("effects-knobs".into(), u64::from(singing)),
                                div().flex().flex_col().gap_2().map(|this| {
                                    if singing {
                                        this.children(
                                            [Knob::LowCut, Knob::Dynamics, Knob::Brightness].map(
                                                |knob| self.knob(knob, current.effects_on, lang),
                                            ),
                                        )
                                    } else {
                                        this.child(
                                            self.amount
                                                .row(
                                                    lang,
                                                    core(lang, keys::EFFECTS_AMOUNT),
                                                    percent,
                                                )
                                                .label(core(lang, keys::EFFECTS_AMOUNT))
                                                .held(!current.effects_on),
                                        )
                                    }
                                }),
                            )
                        }),
                ))
            })
            .when(part == Part::Voice, |this| {
                this.child(section(
                    lang,
                    IconName::Orbit,
                    Some(&self.reverb_fold),
                    keys::REVERB,
                    &[keys::REVERB_LEAD],
                    Switch::new("reverb-on")
                        .checked(current.reverb.enabled)
                        .accessibility_label(core(lang, keys::REVERB_ON))
                        .on_click({
                            let set = set.clone();
                            let fold = self.reverb_fold.clone();
                            move |on, _, cx| {
                                // 入れたら調整の欄を見せる。
                                if *on {
                                    fold.set(true);
                                }
                                set(Change::ReverbOn(*on), cx)
                            }
                        }),
                    div().flex().flex_col().gap_2().children(
                        [Knob::ReverbMix, Knob::ReverbDecay, Knob::ReverbDamping]
                            .map(|knob| self.knob(knob, current.reverb.enabled, lang)),
                    ),
                ))
            })
            .when(part == Part::Voice, |this| {
                this.child(section(
                    lang,
                    IconName::Speech,
                    Some(&self.deesser_fold),
                    keys::DEESSER,
                    &[keys::DEESSER_HINT],
                    Switch::new("deesser-on")
                        .checked(current.deesser.on)
                        .accessibility_label(core(lang, keys::DEESSER_NAMED))
                        .on_click({
                            let fold = self.deesser_fold.clone();
                            move |on, _, cx| {
                                if *on {
                                    fold.set(true);
                                }
                                set(Change::DeEsserOn(*on), cx)
                            }
                        }),
                    self.knob(Knob::DeEsser, current.deesser.on, lang),
                ))
            })
            .when(part == Part::Peak, |this| {
                // 「いま抑えている量」は true-peak 制限だけが持つ。音楽鑑賞は配信用出力が無いため true-peak 制限を出さないが、
                // 以前の保存で ON のままなら、OFF にできるように出す。
                this.child(
                    self.peak
                        .render(lang, music, locked, None, None, send.clone()),
                )
                .when(!music || self.true_peak.enabled() == Some(true), |this| {
                    this.child(
                        self.true_peak
                            .render(lang, music, locked, reduction, None, send),
                    )
                })
            })
    }

    /// 音楽鑑賞の「大きな音を抑える」。独立した「いまの効き」カードは出さず、ON で動作中のときだけ
    /// 抑制量ゲージを同じカード内へ統合して3重表示を無くす。
    pub fn render_music_peak(
        &self,
        lang: Lang,
        view: MusicPeakView<'_>,
        send: OnCommand,
    ) -> impl IntoElement {
        let MusicPeakView {
            locked,
            running,
            reduction,
            reductions,
            now,
        } = view;
        let Some(_) = self.current else {
            return div()
                .text_sm()
                .text_color(color::muted())
                .child(core(lang, keys::SOUND_UNREAD_MUSIC))
                .into_any_element();
        };
        let inline = (running && self.peak.enabled() == Some(true)).then(|| {
            let shown = crate::home::value(chain::shown(true, reductions.peak.held(now)), lang);
            (shown, reductions.peak.gauge())
        });
        crate::part::stack()
            .child(
                self.peak
                    .render(lang, true, locked, None, inline, send.clone()),
            )
            .when(self.true_peak.enabled() == Some(true), |this| {
                this.child(
                    self.true_peak
                        .render(lang, true, locked, reduction, None, send),
                )
            })
            .into_any_element()
    }

    /// 右の列の「いまの効き」（DESIGN.md 10.9）。その子の処理がいま下げている量を、ゲージと数で出す。
    /// 測っていない処理（残響・歯擦音）は何も言わない。止まっている間は1行の案内だけにし、空のゲージを並べない。
    /// `reduction` は `render` に渡すものと同じ（`peak::reduction`）。
    pub fn render_effect(
        &self,
        lang: Lang,
        screen: EffectScreen,
        reduction: Option<peak::Reduction>,
        reductions: &Reductions,
        now: Instant,
    ) -> impl IntoElement {
        let EffectScreen {
            part,
            music,
            running,
        } = screen;
        // 読めていない段は、声の通り道と同じく「—」にする（`effect_row`）。ゲージは ON と確かめた段だけに描く。
        let [noise_on, effects_on, peak_on] = self.stages_on();
        let row = |id: &'static str, key: &'static str, on: Option<bool>, stage: chain::Stage| {
            let value = on.map(|on| crate::home::value(chain::shown(on, stage.held(now)), lang));
            let gauge = (on == Some(true)).then(|| stage.gauge());
            effect_row(id, core(lang, key), value, gauge, None, lang)
        };
        let body = div().flex().flex_col().gap_3().map(|this| {
            if !running {
                return this.child(note(core(lang, keys::EFFECT_STOPPED)));
            }
            match part {
                Part::Noise => this
                    .child(row("effect-noise", keys::NOISE, noise_on, reductions.noise))
                    .children(guard_lamp(
                        self.current.map_or(Guard::Hidden, |sound| {
                            chain::guard(
                                sound.noise_on,
                                sound.voice_guard,
                                reductions.speaking(now),
                            )
                        }),
                        lang,
                    )),
                Part::Voice => this.child(row(
                    "effect-voice",
                    keys::EFFECTS,
                    effects_on,
                    reductions.voice,
                )),
                Part::Peak => this
                    .child(row(
                        "effect-peak",
                        keys::PEAK_TITLE,
                        peak_on,
                        reductions.peak,
                    ))
                    // 配信の最大音量を抑えるは、ON で配信用の出力に効いている間だけ、500ms ごとの読みを出す。
                    // 出している間は、カードの「いま抑えている量」を出さない（`peak::reduction`）。
                    // 1 dB 未満が多いので、カードと同じ 0.1 dB 刻みで出す（`chain::shown_tenths`）。
                    .children(match reduction {
                        Some(peak::Reduction::Effect(db)) => Some(effect_row(
                            "effect-true-peak",
                            core(lang, keys::TRUE_PEAK_TITLE),
                            Some(crate::home::value(chain::shown_tenths(db), lang)),
                            Some(db),
                            Some(core(lang, keys::EFFECT_TRUE_PEAK_HINT)),
                            lang,
                        )),
                        _ => None,
                    }),
                Part::Modes | Part::Check => this,
            }
        });
        // 配信の最大音量を抑えるの数は 0.8 秒の保持でなく 500ms ごとの読みなので、説明を分ける。
        // 音楽鑑賞では配信の制限を出さないので（保存が ON のときは除く）、その説明も出さない。
        let true_peak_shown = !music || self.true_peak.enabled() == Some(true);
        let hint: &[&'static str] = match part {
            Part::Peak if true_peak_shown => &[keys::EFFECT_HINT, keys::EFFECT_TRUE_PEAK_HINT],
            _ => &[keys::EFFECT_HINT],
        };
        Card::new(core(lang, keys::EFFECT_TITLE), body)
            .icon(IconName::AudioLines)
            .hint(lang, paragraphs(lang, hint))
    }
}

/// 「いまの効き」の1行：処理の名前と値、その下にゲージ。読み上げではメーターとして値を伝える。
/// `value` が `None`（読めていない段）は、声の通り道と同じく「—」と見せて「状態を確認できていません」と読む
/// （`home::unread_or`）。
/// `amount_db` は ON と確かめた段だけに渡し、無ければゲージを描かず（高さは取る）、数の値も渡さない。
/// 読み上げの数はゲージと同じ 0〜20 dB に収め、見える値（`value`）は本当の量のままにする。
fn effect_row(
    id: &'static str,
    name: &'static str,
    value: Option<SharedString>,
    amount_db: Option<f32>,
    description: Option<&'static str>,
    lang: Lang,
) -> impl IntoElement {
    let (shown, spoken) = crate::home::unread_or(value, lang);
    div()
        .id(id)
        .role(Role::Meter)
        .aria_label(name)
        .aria_value(spoken)
        .when_some(amount_db, |this, db| {
            this.aria_min_numeric_value(0.0)
                .aria_max_numeric_value(f64::from(chain::GAUGE_RANGE_DB))
                .aria_numeric_value(f64::from(chain::gauge_position(db) * chain::GAUGE_RANGE_DB))
        })
        .when_some(description, |this, description| {
            this.aria_description(description)
        })
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_sm()
                .child(div().min_w_0().child(name))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(shown),
                ),
        )
        .child(crate::part::gauge(amount_db))
}

/// 「声を守る」の灯り。色の点だけで伝えず、点の形（塗り・輪）と文でも分ける。行の高さは変えない。
/// 子の文は読み上げの節を作らないので、同じ文を名前にした Label にする（`docs/gpui/knowledge.md`）。
fn guard_lamp(guard: Guard, lang: Lang) -> Option<impl IntoElement> {
    let (lit, key) = match guard {
        Guard::Hidden => return None,
        Guard::Waiting => (false, keys::GUARD_WAITING),
        Guard::Protecting => (true, keys::GUARD_ACTIVE),
    };
    Some(
        div()
            .id("voice-guard-lamp")
            .role(Role::Label)
            .aria_label(core(lang, key))
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .text_color(if lit {
                color::foreground()
            } else {
                color::muted()
            })
            .child(div().flex_none().size_2().rounded_full().map(|dot| {
                if lit {
                    dot.bg(color::success())
                } else {
                    dot.border_1().border_color(color::muted())
                }
            }))
            .child(core(lang, key)),
    )
}

/// 見出し（と右の ON/OFF）・中身の区画。説明は見出しの ⓘ に出す。
fn section(
    lang: Lang,
    icon: IconName,
    fold: Option<&Fold>,
    title: &'static str,
    lead: &[&'static str],
    switch: Switch,
    body: impl IntoElement,
) -> impl IntoElement {
    Card::new(core(lang, title), body)
        .icon(icon)
        .hint(lang, paragraphs(lang, lead))
        .trailing(switch)
        .when_some(fold, |card, fold| card.fold(fold, false))
}

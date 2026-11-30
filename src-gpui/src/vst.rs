//! VST の画面：並び（上から音が通る順）と、追加。
//! 1つずつ ON/OFF・音量・ミュート・並べ替え（つまみのドラッグと上へ・下へ）・右クリックのメニュー・編集（VST の窓）・削除ができる。候補の検索と音量の範囲は `auralyn-ui-model` の `rack`。
//! 並びと VST の中の設定は、エンジンが変わるたびに保存する（`engine/slots.rs`）。プリセットは音づくりの `presets`。テンプレートは、まだこの画面に無い。

use std::collections::HashMap;

use auralyn_ui_model::rack::{self, Candidate};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::select::{SearchableVec, Select, SelectItem, SelectState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::engine::{Command, Slot};
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, note, OnCommand};

/// 追加の候補の1行。検索は [`Candidate::matches`] に任せる。
#[derive(Clone)]
pub struct Choice(Candidate);

impl SelectItem for Choice {
    type Value = Candidate;

    fn title(&self) -> SharedString {
        self.0.title().into()
    }

    fn value(&self) -> &Candidate {
        &self.0
    }

    fn matches(&self, query: &str) -> bool {
        self.0.matches(query)
    }
}

pub type Choices = SelectState<SearchableVec<Choice>>;

/// 並びへの操作を、どの並びへの命令にするか（声用の並びと、ミックス後の VST で同じ部品を使う）。
#[derive(Clone, Copy)]
pub struct Ops {
    /// 部品の ID の頭（同じ窓に2つの並びがあっても重ならないように）。
    pub prefix: &'static str,
    pub enable: fn(String, bool) -> Command,
    /// その位置へ動かす（上へ・下へは隣、ドラッグは落とした枠の位置）。
    pub place: fn(String, usize) -> Command,
    pub edit: fn(String) -> Command,
    pub remove: fn(String) -> Command,
    pub mute: fn(String, bool) -> Command,
    pub gain: fn(String, f32) -> Command,
    /// 動かしている間の音量（送るだけ）。`None` は離したときだけ送る。
    pub preview_gain: Option<fn(String, f32) -> Command>,
    /// カードの中に並べる。枠を重ねず、地の色の面で1つずつ区切る（DESIGN 5.1）。
    pub inset: bool,
}

/// 声用の並び。
const VOICE: Ops = Ops {
    prefix: "vst",
    enable: |id, enabled| Command::SetPluginEnabled { id, enabled },
    place: |id, to| Command::MovePlugin { id, to },
    edit: Command::OpenEditor,
    remove: Command::RemovePlugin,
    mute: |id, muted| Command::SetPluginMuted { id, muted },
    gain: |id, gain| Command::SetPluginGain { id, gain },
    preview_gain: Some(|id, gain| Command::PreviewPluginGain { id, gain }),
    inset: false,
};

/// 並びの描き方：どの並びか、追加・削除・並べ替えを止めるか（ミックス後の VST は音声を止めてから）、表示言語。
#[derive(Clone, Copy)]
pub struct Look {
    pub ops: Ops,
    pub locked: bool,
    pub lang: Lang,
}

/// 読めている VST ごとの音量のスライダー（ID で引く）。動かしている間は送るだけ、離したら保存する。
#[derive(Default)]
pub struct Gains(HashMap<String, (Entity<SliderState>, Subscription)>);

impl Gains {
    /// 並びに合わせてスライダーを作り直し、値をエンジンの値に合わせる。`send` はスライダーの音量の送り先。
    pub fn sync<V: 'static>(
        &mut self,
        rack: &[Slot],
        ops: Ops,
        window: &mut Window,
        cx: &mut Context<V>,
        send: fn(&mut V, Command),
    ) {
        let mut old = std::mem::take(&mut self.0);
        for slot in rack.iter().filter(|slot| slot.loaded) {
            let (state, subscription) = old.remove(&slot.id).unwrap_or_else(|| {
                let state = cx.new(|_| SliderState::new().min(0.).max(200.).step(1.));
                let id = slot.id.clone();
                let subscription = cx.subscribe(&state, move |this, _, event: &SliderEvent, _| {
                    let command = match event {
                        SliderEvent::Change(_) => ops.preview_gain,
                        SliderEvent::Release(_) => Some(ops.gain),
                    };
                    let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                    if let Some(command) = command {
                        send(
                            this,
                            command(id.clone(), rack::gain_from_percent(value.end())),
                        );
                    }
                });
                (state, subscription)
            });
            let percent = rack::gain_percent(slot.gain);
            state.update(cx, |state, cx| state.set_value(percent, window, cx));
            self.0.insert(slot.id.clone(), (state, subscription));
        }
    }

    /// スライダーと、その値（動かしている間もついてくる）。
    fn get<'a>(&'a self, id: &str, cx: &App) -> Option<(&'a Entity<SliderState>, f32)> {
        self.0
            .get(id)
            .map(|(state, _)| (state, state.read(cx).value().end()))
    }
}

/// 候補を選ぶ欄（検索できる）。
pub fn new_catalog<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Entity<Choices> {
    cx.new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true))
}

/// 候補を入れ替える。選んでいた候補が新しい並びにもあれば、選んだまま残す。
pub fn fill_catalog(
    catalog: &Entity<Choices>,
    candidates: &[Candidate],
    window: &mut Window,
    cx: &mut App,
) {
    let choices = SearchableVec::new(candidates.iter().cloned().map(Choice).collect::<Vec<_>>());
    catalog.update(cx, |state, cx| state.set_items(choices, window, cx));
}

/// 並びの一覧。
pub fn list(
    rack: &[Slot],
    gains: &Gains,
    look: Look,
    cx: &App,
    send: OnCommand,
) -> impl IntoElement {
    let last = rack.len().saturating_sub(1);
    div()
        .id(SharedString::from(format!("{}-rack", look.ops.prefix)))
        .role(Role::List)
        .flex()
        .flex_col()
        .gap_2()
        .children(rack.iter().enumerate().map(|(index, slot)| {
            row(
                slot,
                gains.get(&slot.id, cx),
                index,
                index == last,
                look,
                send.clone(),
            )
        }))
}

pub struct VstPage {
    rack: Vec<Slot>,
    gains: Gains,
    catalog: Entity<Choices>,
    /// 候補を探している。`None` はまだ一度も探していない。
    scanning: Option<bool>,
}

impl VstPage {
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            rack: Vec::new(),
            gains: Gains::default(),
            catalog: new_catalog(window, cx),
            scanning: None,
        }
    }

    /// 開いたとき、まだ探していなければ候補を探す。
    pub fn needs_scan(&self) -> bool {
        self.scanning.is_none()
    }

    pub fn scan_started(&mut self) {
        self.scanning = Some(true);
    }

    /// 並びを替え、音量のスライダーをエンジンの値に合わせる。`send` はスライダーの音量の送り先。
    pub fn set_rack<V: 'static>(
        &mut self,
        rack: Vec<Slot>,
        window: &mut Window,
        cx: &mut Context<V>,
        send: fn(&mut V, Command),
    ) {
        self.gains.sync(&rack, VOICE, window, cx, send);
        self.rack = rack;
    }

    /// 通している VST の数と、並びの数。
    pub fn counts(&self) -> (usize, usize) {
        let passing = self
            .rack
            .iter()
            .filter(|slot| slot.loaded && slot.enabled)
            .count();
        (passing, self.rack.len())
    }

    /// 音を消している VST がある。
    pub fn silenced(&self) -> bool {
        self.rack.iter().any(Slot::silenced)
    }

    /// スキャンの結果が届いた（候補は `refill` で入れる）。
    pub fn scan_done(&mut self) {
        self.scanning = Some(false);
    }

    /// 候補を並べ直す（スキャン中かどうかは変えない）。
    pub fn refill(&self, candidates: &[Candidate], window: &mut Window, cx: &mut App) {
        fill_catalog(&self.catalog, candidates, window, cx);
    }

    pub fn scanning(&self) -> bool {
        self.scanning == Some(true)
    }

    pub fn scan_failed(&mut self) {
        self.scanning = Some(false);
    }

    /// ホームの右の列の先頭に置く短い一覧：通す・外すと編集だけ。足す・並べ替えるのは VST の画面で。
    pub fn render_quick(
        &self,
        lang: Lang,
        send: OnCommand,
        on_open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        card(
            core(lang, keys::RAIL_VST),
            Button::new("vst-quick-open")
                .label(core(lang, keys::VST_OPEN_PAGE))
                .ghost()
                .small()
                .on_click(move |_, window, cx| on_open(window, cx)),
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when(self.rack.is_empty(), |this| {
                    this.child(note(core(lang, keys::VST_EMPTY)))
                })
                .children(
                    self.rack
                        .iter()
                        .enumerate()
                        .map(|(index, slot)| quick_row(index, slot, lang, send.clone())),
                ),
        )
        .icon(IconName::SlidersHorizontal)
    }

    pub fn render(&self, lang: Lang, cx: &App, send: OnCommand) -> impl IntoElement {
        let scanning = self.scanning == Some(true);
        let chosen = self.catalog.read(cx).selected_value().cloned();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .max_w(px(640.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w(px(240.)).child(
                            Select::new(&self.catalog)
                                .placeholder(core(lang, keys::VST_SEARCH))
                                .search_placeholder(core(lang, keys::VST_SEARCH))
                                .accessibility_label(core(lang, keys::VST_ADD))
                                .disabled(scanning),
                        ),
                    )
                    .child({
                        let send = send.clone();
                        Button::new("vst-add")
                            .label(core(lang, keys::VST_ADD))
                            .primary()
                            .disabled(chosen.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(candidate) = chosen.clone() {
                                    send(Command::AddPlugin(candidate), cx);
                                }
                            })
                    })
                    .child({
                        let send = send.clone();
                        Button::new("vst-refresh")
                            .label(core(lang, keys::VST_REFRESH))
                            .outline()
                            .loading(scanning)
                            .disabled(scanning)
                            .on_click(move |_, _, cx| send(Command::ScanPlugins, cx))
                    }),
            )
            .when(scanning, |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(color::muted())
                        .child(core(lang, keys::VST_SCANNING)),
                )
            })
            .map(|this| {
                if self.rack.is_empty() {
                    this.child(
                        Empty::new().header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child(core(lang, keys::VST_EMPTY)))
                                .description(
                                    EmptyDescription::new()
                                        .child(core(lang, keys::VST_EMPTY_SCOPE)),
                                ),
                        ),
                    )
                } else {
                    let look = Look {
                        ops: VOICE,
                        locked: false,
                        lang,
                    };
                    this.child(list(&self.rack, &self.gains, look, cx, send.clone()))
                }
            })
            .when(self.rack.iter().any(|slot| !slot.loaded), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_1p5()
                        .child(
                            Button::new("vst-reload-missing")
                                .label(core(lang, keys::VST_RELOAD_MISSING))
                                .outline()
                                .small()
                                .on_click(move |_, _, cx| send(Command::ReloadMissing, cx)),
                        )
                        .child(note(core(lang, keys::VST_RELOAD_MISSING_HINT))),
                )
            })
    }
}

/// 並びの1枠。1段目は番号・名前（OFF・ミュートの札）・ON/OFF、2段目は編集・上へ・下へ・削除、3段目は音量とミュート。
/// 1024 幅の2列（1列 約 320px）でも名前が読めるよう、1段目には名前と ON/OFF だけを置く。
fn row(
    slot: &Slot,
    gain: Option<(&Entity<SliderState>, f32)>,
    index: usize,
    last: bool,
    look: Look,
    send: OnCommand,
) -> impl IntoElement {
    let Look { ops, locked, lang } = look;
    let prefix = ops.prefix;
    let name = slot.name.as_str();
    let named = |key| core_with(lang, key, &[("arg0", &name)]);
    // 並べ替えと削除は、名前の幅を取らないようアイコンだけにし、ツールチップで名前を出す。
    let icon_button = |suffix: &str, icon: IconName, label: String| {
        Button::new(SharedString::from(format!("{prefix}-{suffix}-{}", slot.id)))
            .icon(icon)
            .ghost()
            .small()
            .tooltip(label.clone())
            .accessibility_label(label)
    };
    let id = slot.id.clone();
    let enabled = slot.enabled;
    let loaded = slot.loaded;
    // 読めていない VST は、削除だけを出す（ほかの操作は子に届かない）。
    let tag = if !loaded {
        Some(keys::VST_NOT_LOADED)
    } else if !enabled {
        Some(keys::VST_OFF)
    } else if slot.muted {
        Some(keys::VST_MUTED)
    } else {
        None
    };
    let top = div()
        .flex()
        .items_center()
        .gap_2()
        .child(grip(slot, look))
        .child(
            div()
                .flex_none()
                .w(px(20.))
                .text_sm()
                .text_color(color::muted())
                .child(format!("{}", index + 1)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .when(tag.is_some(), |this| this.text_color(color::muted()))
                        .child(name.to_owned()),
                )
                .when_some(tag, |this, tag| {
                    this.child(
                        div()
                            .flex_none()
                            .px_1()
                            .rounded(px(color::radius("xs")))
                            .border_1()
                            .border_color(color::border())
                            .text_xs()
                            .child(core(lang, tag)),
                    )
                }),
        )
        .when(loaded, |this| {
            let send = send.clone();
            let id = id.clone();
            this.child(
                Switch::new(SharedString::from(format!("{prefix}-enable-{}", slot.id)))
                    .checked(enabled)
                    .accessibility_label(named(keys::VST_ENABLE))
                    .on_click(move |checked, _, cx| send((ops.enable)(id.clone(), *checked), cx)),
            )
        });
    // 2段目：編集・並べ替え・削除。つまみと番号の幅だけ字下げして名前にそろえる。
    let tools = div()
        .flex()
        .items_center()
        .gap_1()
        .pl(px(INDENT))
        .when(loaded, |this| {
            let edit = (ops.edit)(slot.id.clone());
            let up = (ops.place)(slot.id.clone(), index.saturating_sub(1));
            let down = (ops.place)(slot.id.clone(), index + 1);
            let (edit_send, up_send, down_send) = (send.clone(), send.clone(), send.clone());
            this.child(
                Button::new(SharedString::from(format!("{prefix}-edit-{}", slot.id)))
                    .label(core(lang, keys::VST_EDIT))
                    .icon(IconName::SquarePen)
                    .outline()
                    .small()
                    .accessibility_label(named(keys::VST_EDIT_NAMED))
                    .on_click(move |_, _, cx| edit_send(edit.clone(), cx)),
            )
            .child(
                icon_button(
                    "up",
                    IconName::ArrowUp,
                    format!("{name} {}", core(lang, keys::VST_UP)),
                )
                .disabled(locked || index == 0)
                .on_click(move |_, _, cx| up_send(up.clone(), cx)),
            )
            .child(
                icon_button(
                    "down",
                    IconName::ArrowDown,
                    format!("{name} {}", core(lang, keys::VST_DOWN)),
                )
                .disabled(locked || last)
                .on_click(move |_, _, cx| down_send(down.clone(), cx)),
            )
        })
        .child(div().flex_1())
        .child(
            icon_button("remove", IconName::Trash, named(keys::VST_REMOVE_NAMED))
                .disabled(locked)
                .on_click({
                    let title = named(keys::VST_REMOVE_TITLE);
                    let command = (ops.remove)(slot.id.clone());
                    let send = send.clone();
                    move |_, window, cx| {
                        confirm_remove(&title, command.clone(), lang, send.clone(), window, cx)
                    }
                }),
        );
    let menu = Menu {
        id: slot.id.clone(),
        title: named(keys::VST_REMOVE_TITLE),
        enabled,
        muted: slot.muted,
        loaded,
        index,
        last,
    };
    div()
        .id(SharedString::from(format!("{prefix}-slot-{}", slot.id)))
        .role(Role::ListItem)
        .aria_label(name.to_owned())
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(px(crate::color::radius("sm")))
        // 枠の線は、落とす先の目印（drag_over）にも使うので、カードの中でも幅を取っておく。
        .border_1()
        .map(|this| {
            if ops.inset {
                this.border_color(color::background())
                    .bg(color::background())
            } else {
                this.border_color(color::border()).bg(color::card())
            }
        })
        .child(top)
        .child(tools)
        .when(!locked, |this| {
            let send = send.clone();
            let id = slot.id.clone();
            this.can_drop(move |dragged, _, _| {
                dragged
                    .downcast_ref::<Dragged>()
                    .is_some_and(|dragged| dragged.prefix == prefix && dragged.id != id)
            })
            .drag_over::<Dragged>(|style, _, _, _| style.border_color(color::primary()))
            .on_drop(move |dragged: &Dragged, _, cx| {
                send((ops.place)(dragged.id.clone(), index), cx)
            })
        })
        .when_some(gain, |this, (gain, percent)| {
            this.child(volume(slot, gain, percent, look, send.clone()))
        })
        .context_menu(move |popup, _, _| menu.build(popup, look, send.clone()))
}

/// つまみ（16px）・間（8px）・番号（20px）・間（8px）。2段目と音量を名前にそろえる字下げ。
const INDENT: f32 = 52.;

/// ドラッグ中の枠：どの並びの、どの VST か。並びの外へは落とせない。
#[derive(Clone)]
struct Dragged {
    prefix: &'static str,
    id: String,
    name: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded(px(crate::color::radius("sm")))
            .border_1()
            .border_color(color::primary())
            .bg(color::card())
            // ドラッグ中の見た目は窓の根として別に描かれ、画面の文字色・書体を受け継がない。
            .text_color(color::foreground())
            .font_family(crate::typeface::FAMILY)
            .text_sm()
            .opacity(color::opacity("hover"))
            .child(self.name.clone())
    }
}

/// 並べ替えのつまみ。押したまま動かすと、ほかの枠へ落とせる（キーでは上へ・下へのボタン）。
/// 並べ替えを止めている間と読めていない VST（削除だけ）は、場所は残して色だけ薄くする。
fn grip(slot: &Slot, look: Look) -> impl IntoElement {
    let Look { ops, locked, lang } = look;
    let movable = slot.loaded && !locked;
    let dragged = Dragged {
        prefix: ops.prefix,
        id: slot.id.clone(),
        name: slot.name.clone().into(),
    };
    div()
        .id(SharedString::from(format!(
            "{}-grip-{}",
            ops.prefix, slot.id
        )))
        .flex_none()
        .w(px(16.))
        .flex()
        .justify_center()
        .text_color(color::muted())
        .when(!movable, |this| this.opacity(color::opacity("half")))
        .child(Icon::new(IconName::GripVertical).small())
        .when(movable, |this| {
            this.cursor_grab()
                .tooltip(move |window, cx| {
                    Tooltip::new(core(lang, keys::VST_DRAG)).build(window, cx)
                })
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
        })
}

/// 枠の右クリックのメニューに要る値。
struct Menu {
    id: String,
    title: String,
    enabled: bool,
    muted: bool,
    loaded: bool,
    index: usize,
    last: bool,
}

impl Menu {
    /// 編集・有効・ミュート・上へ・下へ・削除。読めていない VST は削除だけ。
    fn build(&self, popup: PopupMenu, look: Look, send: OnCommand) -> PopupMenu {
        let Look { ops, locked, lang } = look;
        let item = |label: &'static str, command: Command, disabled: bool| {
            let send = send.clone();
            PopupMenuItem::new(core(lang, label))
                .disabled(disabled)
                .on_click(move |_, _, cx| send(command.clone(), cx))
        };
        let id = || self.id.clone();
        let remove = {
            let title = self.title.clone();
            let command = (ops.remove)(id());
            let send = send.clone();
            PopupMenuItem::new(core(lang, keys::REMOVE_SHORT))
                .disabled(locked)
                .on_click(move |_, window, cx| {
                    confirm_remove(&title, command.clone(), lang, send.clone(), window, cx)
                })
        };
        popup
            .when(self.loaded, |popup| {
                popup
                    .item(item(keys::VST_EDIT, (ops.edit)(id()), false))
                    .item(
                        item(keys::VST_ON, (ops.enable)(id(), !self.enabled), false)
                            .checked(self.enabled),
                    )
                    .item(
                        item(keys::VST_MUTE, (ops.mute)(id(), !self.muted), false)
                            .checked(self.muted),
                    )
                    .separator()
                    .item(item(
                        keys::VST_UP,
                        (ops.place)(id(), self.index.saturating_sub(1)),
                        locked || self.index == 0,
                    ))
                    .item(item(
                        keys::VST_DOWN,
                        (ops.place)(id(), self.index + 1),
                        locked || self.last,
                    ))
                    .separator()
            })
            .item(remove)
    }
}

/// 下の行：音量（0〜200%）と、ミュート。番号の幅だけ字下げして名前にそろえる。
fn volume(
    slot: &Slot,
    gain: &Entity<SliderState>,
    percent: f32,
    look: Look,
    send: OnCommand,
) -> impl IntoElement {
    let Look { ops, lang, .. } = look;
    let name = slot.name.as_str();
    let named = |key| core_with(lang, key, &[("arg0", &name)]);
    let command = (ops.mute)(slot.id.clone(), !slot.muted);
    div()
        .flex()
        .items_center()
        .gap_3()
        .pl(px(INDENT))
        .child(div().flex_1().child(crate::part::slider(
            gain,
            crate::part::Guide {
                range: (0., 200.),
                value: percent,
                mark: Some(100.),
                disabled: false,
                label: named(keys::VST_GAIN_NAMED).into(),
            },
        )))
        .child(
            div()
                .flex_none()
                .w(px(48.))
                .text_sm()
                .text_color(color::muted())
                .child(format!("{percent}%")),
        )
        .child(
            Button::new(SharedString::from(format!(
                "{}-mute-{}",
                ops.prefix, slot.id
            )))
            .label(core(lang, keys::VST_MUTE))
            // 音を消しているときは危険の色にし、通常のトグルと見分ける。
            .map(|this| {
                if slot.muted {
                    this.danger()
                } else {
                    this.outline()
                }
            })
            .small()
            .toggled(slot.muted)
            .accessibility_label(named(keys::VST_MUTE_NAMED))
            .on_click(move |_, _, cx| send(command.clone(), cx)),
        )
}

/// ホームの短い一覧の1行：番号・名前（状態の札）・編集・通す/外す。行の高さは札や操作の有無で変えない。
fn quick_row(index: usize, slot: &Slot, lang: Lang, send: OnCommand) -> impl IntoElement {
    let name = slot.name.as_str();
    let named = |key| core_with(lang, key, &[("arg0", &name)]);
    let id = slot.id.clone();
    let enabled = slot.enabled;
    let edit = (VOICE.edit)(slot.id.clone());
    let edit_send = send.clone();
    let tag = if !slot.loaded {
        Some(keys::VST_NOT_LOADED)
    } else if slot.silenced() {
        Some(keys::VST_MUTED)
    } else {
        None
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(QUICK_ROW_HEIGHT))
        .child(
            div()
                .flex_none()
                .w(px(20.))
                .text_sm()
                .text_color(color::muted())
                .child(format!("{}", index + 1)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .when(!slot.loaded || !enabled, |this| {
                    this.text_color(color::muted())
                })
                .child(name.to_owned()),
        )
        .when_some(tag, |this, tag| {
            this.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(if slot.loaded {
                        color::warning()
                    } else {
                        color::muted()
                    })
                    .child(core(lang, tag)),
            )
        })
        .when(slot.loaded, |this| {
            this.child(
                Button::new(SharedString::from(format!("quick-edit-{}", slot.id)))
                    .icon(IconName::SquarePen)
                    .ghost()
                    .small()
                    .tooltip(named(keys::VST_EDIT_NAMED))
                    .accessibility_label(named(keys::VST_EDIT_NAMED))
                    .on_click(move |_, _, cx| edit_send(edit.clone(), cx)),
            )
            .child(
                Switch::new(SharedString::from(format!("quick-enable-{}", slot.id)))
                    .checked(enabled)
                    .accessibility_label(named(keys::VST_ENABLE))
                    .on_click(move |checked, _, cx| send((VOICE.enable)(id.clone(), *checked), cx)),
            )
        })
}

/// ホームの短い一覧の行の高さ（小さいボタンに合わせ、札や操作の有無で変えない）。
const QUICK_ROW_HEIGHT: f32 = 28.;

/// 削除の前に確かめる。VST の中の設定は戻せないので、押し間違いで消さない。
fn confirm_remove(
    title: &str,
    remove: Command,
    lang: Lang,
    send: OnCommand,
    window: &mut Window,
    cx: &mut App,
) {
    let title = SharedString::from(title.to_owned());
    window.open_alert_dialog(cx, move |alert, _, _| {
        let send = send.clone();
        let remove = remove.clone();
        alert
            .title(title.clone())
            .description(core(lang, keys::VST_REMOVE_WARNING))
            .ok_text(core(lang, keys::VST_CONFIRM_REMOVE))
            .ok_variant(ButtonVariant::Danger)
            .cancel_text(core(lang, keys::CANCEL))
            .show_cancel(true)
            .on_ok(move |_, _, cx| {
                send(remove.clone(), cx);
                true
            })
    });
}

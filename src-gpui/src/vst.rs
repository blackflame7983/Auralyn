//! VST の画面：並び（上から音が通る順）と、追加。
//! 1つずつ ON/OFF・音量・ミュート・並べ替え（つまみのドラッグと上へ・下へ）・右クリックのメニュー・編集（VST の窓）・削除ができる。候補の検索と音量の範囲は `auralyn-ui-model` の `rack`。
//! 並びと VST の中の設定は、エンジンが変わるたびに保存する（`engine/slots.rs`）。プリセットは音づくりの `presets`。テンプレートは、まだこの画面に無い。
//! 追加の候補はお気に入り（`favorite_file`）を先頭にし、選んだ候補の詳細を畳んで出す。お気に入りは並びの行の ★ で足す・外す。読み込めなかった VST は1つずつ調べ直せる。

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use auralyn_ui_model::rack::{self, Candidate, Rack, Scan, ScanResult, Vacant};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{ButtonVariant, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::select::{SearchableVec, SelectItem, SelectState};
use gpui_kit::component::slider::SliderEvent;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{Button, Select, Switch};
use crate::engine::{Command, Slot};
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, disclosure, note, Fold, Level, OnCommand, Unfold};

/// 追加の候補の1行。お気に入りには印を付ける。検索は [`Candidate::matches`] に任せる。
#[derive(Clone)]
pub struct Choice {
    candidate: Candidate,
    favorite: bool,
}

impl SelectItem for Choice {
    type Value = Candidate;

    fn title(&self) -> SharedString {
        rack::candidate_title(&self.candidate, self.favorite).into()
    }

    fn value(&self) -> &Candidate {
        &self.candidate
    }

    fn matches(&self, query: &str) -> bool {
        self.candidate.matches(query)
    }
}

type Choices = SelectState<SearchableVec<Choice>>;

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
    /// 動かしている間の音量（送るだけ）。
    pub preview_gain: fn(String, f32) -> Command,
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
    preview_gain: |id, gain| Command::PreviewPluginGain { id, gain },
};

/// 並びの行で、VST のファイルをお気に入りに足す・外す。
pub type OnFavorite = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// 並びの行に出すお気に入り（`favorite_file`）。
pub struct Favoriting<'a> {
    pub favorites: &'a [String],
    pub on_toggle: OnFavorite,
}

/// 並びの描き方：どの並びか、追加・削除・並べ替えを止めるか（ミックス後の VST は音声を止めてから）、表示言語、
/// お気に入りの切り替え（ミックス後の VST には出さないので `None`）。
#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub ops: Ops,
    pub locked: bool,
    pub lang: Lang,
    pub favoriting: Option<&'a Favoriting<'a>>,
}

/// 読めている VST ごとの音量のスライダー（ID で引く）。動かしている間は送るだけ、離したら保存する。
#[derive(Default)]
pub struct Gains(HashMap<String, (Level, Subscription)>);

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
            let (level, subscription) = old.remove(&slot.id).unwrap_or_else(|| {
                let level = Level::new(cx, (0., 200., 1.), 100.);
                let id = slot.id.clone();
                let subscription =
                    cx.subscribe(level.state(), move |this, _, event: &SliderEvent, _| {
                        let command = match event {
                            SliderEvent::Change(_) => ops.preview_gain,
                            SliderEvent::Release(_) => ops.gain,
                        };
                        let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                        send(
                            this,
                            command(id.clone(), rack::gain_from_percent(value.end())),
                        );
                    });
                (level, subscription)
            });
            // 動かしている間に届いた並びでは、つまみを戻さない（離したときの値が送られる）。
            level.sync(rack::gain_percent(slot.gain), window, cx);
            self.0.insert(slot.id.clone(), (level, subscription));
        }
    }

    fn get(&self, id: &str) -> Option<&Level> {
        self.0.get(id).map(|(level, _)| level)
    }
}

/// 候補を選ぶ欄（検索できる）。一覧は候補の名前が読める幅まで、欄より広く開く（#1075）。
pub struct Catalog {
    state: Entity<Choices>,
    /// いちばん長い候補の行の幅。
    content: Pixels,
    /// 前の描画で測った、欄と、欄を置いた行の幅。
    field: Rc<Cell<Pixels>>,
    row: Rc<Cell<Pixels>>,
}

/// 一覧の行で、候補の名前のほかに要る幅（gpui-component 0.11.0：一覧の枠線と余白、行の左右の余白、選んだ印）。
const CHOICE_EDGES: Pixels = px(52.);

impl Catalog {
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            state: cx.new(|cx| {
                SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true)
            }),
            content: px(0.),
            field: Rc::default(),
            row: Rc::default(),
        }
    }

    /// 候補を入れ替える。選んでいた候補が新しい並びにもあれば、選んだまま残す。
    pub fn fill(
        &mut self,
        candidates: &[Candidate],
        favorites: &[String],
        window: &mut Window,
        cx: &mut App,
    ) {
        let choices: Vec<_> = candidates
            .iter()
            .map(|candidate| Choice {
                candidate: candidate.clone(),
                favorite: rack::is_favorite(favorites, &candidate.path),
            })
            .collect();
        // 一覧の行の字は `text_sm`（0.875rem）。
        let size = window.rem_size() * 0.875;
        let face = font(cx.theme().font_family.clone());
        let widest = choices
            .iter()
            .map(|choice| {
                // 1行に並べる字に改行は渡せない（VST の名前は外から来る）。
                let title: SharedString = choice.title().replace(['\r', '\n'], " ").into();
                let run = TextRun {
                    len: title.len(),
                    font: face.clone(),
                    color: color::foreground(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(title, size, &[run], None)
                    .width
            })
            .fold(px(0.), Pixels::max);
        self.content = widest + CHOICE_EDGES;
        self.state.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(choices), window, cx)
        });
    }

    /// 選んでいる候補。
    pub fn chosen(&self, cx: &App) -> Option<Candidate> {
        self.state.read(cx).selected_value().cloned()
    }

    /// 欄と「追加」を並べる行。折り返せる。`picker` はこの行に置く。
    pub fn row(&self) -> Div {
        div()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(measure(&self.row))
    }

    /// 選ぶ欄。`prompt` は選ぶ前の文と検索の欄の文、`name` は読み上げの名前。
    pub fn picker(&self, prompt: &'static str, name: &'static str, disabled: bool) -> Div {
        let width = rack::menu_width(
            self.content.as_f32(),
            self.field.get().as_f32(),
            self.row.get().as_f32(),
        );
        div()
            .relative()
            .flex_1()
            .min_w(color::width("flex-min"))
            .child(measure(&self.field))
            .child(
                Select::new(&self.state)
                    .placeholder(prompt)
                    .search_placeholder(prompt)
                    .accessibility_label(name)
                    .when_some(width, |this, width| this.menu_width(px(width)))
                    .disabled(disabled),
            )
    }

    /// 「追加」を押したときの処理：選んだ候補を渡し、欄を空に戻す。
    /// 空にすると「追加」は押せなくなるので、キーで押したときはフォーカスを欄へ戻す。
    pub fn on_add(
        &self,
        add: impl Fn(Candidate, &mut App) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let state = self.state.clone();
        move |_, window, cx| {
            let Some(candidate) = state.read(cx).selected_value().cloned() else {
                return;
            };
            state.update(cx, |state, cx| {
                state.set_selected_index(None, window, cx);
                if window.last_input_was_keyboard() {
                    state.focus(window, cx);
                }
                cx.notify();
            });
            add(candidate, cx);
        }
    }
}

/// 親の幅を測って覚える（描かない）。一覧の幅は描く前に決めるので、測った幅が変わったら次の描画でやり直す。
fn measure(width: &Rc<Cell<Pixels>>) -> impl IntoElement {
    let width = width.clone();
    canvas(
        move |bounds, window, _| {
            if width.replace(bounds.size.width) != bounds.size.width {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// 並びの一覧。
pub fn list(rack: &[Slot], gains: &Gains, look: Look<'_>, send: OnCommand) -> impl IntoElement {
    let last = rack.len().saturating_sub(1);
    // 今の並びの ID。ドラッグ中に並びが変わっても、差し込む線を落としたときの位置で引く。
    let order: Rc<[String]> = rack.iter().map(|slot| slot.id.clone()).collect();
    div()
        .id(SharedString::from(format!("{}-rack", look.ops.prefix)))
        .role(Role::List)
        .flex()
        .flex_col()
        .gap_2()
        .children(rack.iter().enumerate().map(|(index, slot)| {
            row(
                slot,
                gains.get(&slot.id),
                index,
                index == last,
                look,
                order.clone(),
                send.clone(),
            )
        }))
}

/// 並びに枠が無いときの文。読み終える前に「まだありません」と言わない。
fn vacant_title(vacant: Vacant) -> &'static str {
    match vacant {
        Vacant::Loading => keys::VST_LOADING,
        Vacant::Empty => keys::VST_EMPTY,
    }
}

pub struct VstPage {
    rack: Rack<Slot>,
    gains: Gains,
    catalog: Catalog,
    scan: Scan,
    /// 直前のスキャンで読み込めなかった VST。
    failures: Vec<rack::ScanFailure>,
    /// 選んだ候補の詳細の開閉（普段は畳む）。
    details: Fold,
}

/// 音楽鑑賞で「設定 ＞ プラグイン管理」へ移るためのコールバック。
pub type OnOpenPlugins = Rc<dyn Fn(&mut Window, &mut App)>;

impl VstPage {
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            rack: Rack::Loading,
            gains: Gains::default(),
            catalog: Catalog::new(window, cx),
            scan: Scan::NotYet,
            failures: Vec::new(),
            details: Fold::default(),
        }
    }

    /// 開いたとき、まだ探していなければ候補を探す。
    pub fn needs_scan(&self) -> bool {
        self.scan == Scan::NotYet
    }

    /// 探すよう頼む。今すぐ始めるなら `true`（`Scan::request`）。
    pub fn request_scan(&mut self) -> bool {
        self.scan.request()
    }

    /// 結果が届いた。頼まれていた探し直しを始めるなら `true`（`Scan::restart`）。
    pub fn restart_scan(&mut self) -> bool {
        self.scan.restart()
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
        self.rack = Rack::Listed(rack);
    }

    /// 通している VST の数と、並びの数。並びをまだ読み終えていなければ `None`。
    pub fn counts(&self) -> Option<(usize, usize)> {
        (self.rack.vacant() != Some(Vacant::Loading))
            .then(|| (self.passing_count(), self.rack.slots().len()))
    }

    /// 通している VST の数。読み終える前は 0 なので、数を見せるときは [`Self::counts`] を使う。
    pub fn passing_count(&self) -> usize {
        self.rack
            .slots()
            .iter()
            .filter(|slot| slot.loaded && slot.enabled)
            .count()
    }

    /// 音を消している VST がある。
    pub fn silenced(&self) -> bool {
        self.rack.slots().iter().any(Slot::silenced)
    }

    /// スキャンの結果が届いた（候補は `refill` で入れる）。
    pub fn scan_done(&mut self) {
        self.scan = Scan::Finished;
    }

    /// 読み込めなかった VST を、届いたスキャンの結果に替える。
    pub fn set_failures(&mut self, failures: Vec<rack::ScanFailure>) {
        self.failures = failures;
    }

    /// 候補を並べ直す（スキャン中かどうかは変えない）。
    pub fn refill(
        &mut self,
        candidates: &[Candidate],
        favorites: &[String],
        window: &mut Window,
        cx: &mut App,
    ) {
        self.catalog.fill(candidates, favorites, window, cx);
    }

    /// その ID の VST が、読めていて音を通す設定になっている。
    pub fn passing(&self, id: &str) -> bool {
        self.rack
            .slots()
            .iter()
            .any(|slot| slot.id == id && slot.loaded && slot.enabled)
    }

    pub fn scanning(&self) -> bool {
        self.scan.scanning()
    }

    pub fn scan_failed(&mut self) {
        self.scan = Scan::Failed;
    }

    /// ホームの右の列の先頭に置く短い一覧：通す・外すと編集だけ。足す・並べ替えるのは VST の画面で。
    /// `open_label` はその画面へ移るボタンの名前（使い道で行き先が違う）。
    pub fn render_quick(
        &self,
        lang: Lang,
        open_label: &'static str,
        send: OnCommand,
        on_open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        card(
            core(lang, keys::RAIL_VST),
            Button::new("vst-quick-open")
                .label(open_label)
                .ghost()
                .small()
                .on_click(move |_, window, cx| on_open(window, cx)),
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when_some(self.rack.vacant(), |this, vacant| {
                    this.child(note(core(lang, vacant_title(vacant))))
                })
                .children(
                    self.rack
                        .slots()
                        .iter()
                        .enumerate()
                        .map(|(index, slot)| quick_row(index, slot, lang, send.clone())),
                ),
        )
        .icon(IconName::SlidersHorizontal)
    }

    /// VST のページの左：上に候補の検索と追加、下に並び（音が通る順）。
    /// 狭い窓で1列に折り返しても、足す操作が並びより先に（Tab でも先に）来るよう、並びのカードの先頭に置く。
    /// `on_favorite` は、並びの行の VST のファイルをお気に入りに足す・外す。
    /// `on_open_plugins` が `Some`（音楽鑑賞）のときは、右列の再スキャンカードを置かず、
    /// 検索欄の横に再スキャンのアイコンボタンと「探すフォルダー」への入口、異常時だけの短い案内をここへ集約する。
    pub fn render(
        &self,
        lang: Lang,
        favorites: &[String],
        cx: &App,
        send: OnCommand,
        on_favorite: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_open_plugins: Option<OnOpenPlugins>,
    ) -> impl IntoElement {
        let scanning = self.scanning();
        let chosen = self.catalog.chosen(cx);
        let favoriting = Favoriting {
            favorites,
            on_toggle: Rc::new(on_favorite),
        };
        let details = chosen.as_ref().map(|candidate| {
            let open = self.details.is_open();
            // 開閉の行と中身を1つの入れ物にまとめ、閉じている間にカードの間隔が2つ分にならないようにする。
            div()
                .flex()
                .flex_col()
                .child(disclosure(
                    "vst-details",
                    &self.details,
                    open,
                    core(lang, keys::VST_DETAILS),
                    div().text_sm().child(core(lang, keys::VST_DETAILS)),
                    cx,
                ))
                .child(Unfold::new(
                    "vst-details-body",
                    &self.details,
                    open,
                    rems(0.5),
                    // お気に入りを足すのは並びの行からだけ。外すのは、並びに足さなくてもここでできる。
                    candidate_details(candidate, lang).when(
                        rack::is_favorite(favorites, &candidate.path),
                        |this| {
                            let on_toggle = favoriting.on_toggle.clone();
                            let path = candidate.path.clone();
                            this.child(
                                div().flex().child(
                                    Button::new("vst-candidate-unfavorite")
                                        .label(core(lang, keys::VST_FAVORITE_REMOVE))
                                        .outline()
                                        .small()
                                        .on_click(move |_, window, cx| {
                                            on_toggle(&path, window, cx)
                                        }),
                                ),
                            )
                        },
                    ),
                ))
        });
        let compact_scan = on_open_plugins.is_some();
        let has_missing = self.rack.slots().iter().any(|slot| !slot.loaded);
        let failure_count = self.failures.len();
        crate::part::panel()
            .child(
                self.catalog
                    .row()
                    .child(self.catalog.picker(
                        core(lang, keys::VST_SEARCH),
                        core(lang, keys::VST_ADD),
                        scanning,
                    ))
                    .child({
                        let send = send.clone();
                        Button::new("vst-add")
                            .label(core(lang, keys::VST_ADD))
                            .primary()
                            // 探している間は欄も使えないので、欄へ戻すフォーカス（`on_add`）の行き先が無い。
                            .disabled(scanning || chosen.is_none())
                            .on_click(self.catalog.on_add(move |candidate, cx| {
                                send(Command::AddPlugin(candidate), cx)
                            }))
                    })
                    .when(compact_scan, |this| {
                        let send = send.clone();
                        this.child(
                            Button::new("vst-refresh")
                                .icon(IconName::RefreshCw)
                                .outline()
                                .loading(scanning)
                                .disabled(scanning)
                                .tooltip(core(lang, keys::VST_REFRESH))
                                .accessibility_label(core(lang, keys::VST_REFRESH))
                                .on_click(move |_, _, cx| send(Command::ScanPlugins, cx)),
                        )
                    })
                    .when_some(on_open_plugins, |this, open| {
                        this.child(
                            Button::new("vst-open-folders")
                                .label(core(lang, keys::SCAN_FOLDERS))
                                .icon(IconName::FolderSearch)
                                .outline()
                                .on_click(move |_, window, cx| open(window, cx)),
                        )
                    }),
            )
            .when(compact_scan && (has_missing || failure_count > 0), |this| {
                let send = send.clone();
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when(has_missing, |this| {
                            let send = send.clone();
                            this.child(
                                Button::new("vst-reload-missing")
                                    .label(core(lang, keys::VST_RELOAD_MISSING))
                                    .outline()
                                    .small()
                                    .on_click(move |_, _, cx| send(Command::ReloadMissing, cx)),
                            )
                        })
                        .when(failure_count > 0, |this| {
                            this.child(
                                div()
                                    .flex_1()
                                    .min_w(color::width("flex-min"))
                                    .text_xs()
                                    .text_color(color::warning())
                                    .child(core_with(
                                        lang,
                                        keys::VST_FAILED_WHERE,
                                        &[
                                            ("folders", &core(lang, keys::SCAN_FOLDERS)),
                                            ("failed", &core(lang, keys::VST_FAILED_TITLE)),
                                        ],
                                    )),
                            )
                        }),
                )
            })
            .children(details)
            .map(|this| {
                if let Some(vacant) = self.rack.vacant() {
                    this.child(
                        Empty::new().header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child(core(lang, vacant_title(vacant))))
                                .when(vacant == Vacant::Empty, |this| {
                                    this.description(
                                        EmptyDescription::new()
                                            .child(core(lang, keys::VST_EMPTY_SCOPE)),
                                    )
                                }),
                        ),
                    )
                } else {
                    let look = Look {
                        ops: VOICE,
                        locked: false,
                        lang,
                        favoriting: Some(&favoriting),
                    };
                    this.child(list(self.rack.slots(), &self.gains, look, send))
                }
            })
    }

    /// 候補を探し直すボタン。声では「探すフォルダー」の見出しの行、音楽鑑賞ではプラグイン管理の先頭に置く。
    pub fn render_refresh(&self, lang: Lang, send: OnCommand) -> Button {
        let scanning = self.scanning();
        Button::new("vst-refresh")
            .label(core(lang, keys::VST_REFRESH))
            .outline()
            .small()
            .loading(scanning)
            .disabled(scanning)
            .on_click(move |_, _, cx| send(Command::ScanPlugins, cx))
    }

    /// 音楽鑑賞のプラグイン管理の先頭：候補を探し直す・その様子・読めていない VST の読み直し。
    pub fn render_scan(&self, lang: Lang, send: OnCommand) -> Div {
        let scanning = self.scanning();
        crate::part::panel()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.render_refresh(lang, send.clone()))
                    .when(scanning, |this| {
                        this.child(note(core(lang, keys::VST_SCANNING)))
                    }),
            )
            .children(self.render_reload_missing(lang, send))
    }

    /// 読めていない VST の読み直し。読めていない VST が無ければ出さない。
    pub fn render_reload_missing(&self, lang: Lang, send: OnCommand) -> Option<Div> {
        self.rack.slots().iter().any(|slot| !slot.loaded).then(|| {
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
                .child(note(core(lang, keys::VST_RELOAD_MISSING_HINT)))
        })
    }

    /// 探し終えたあとの次の1手（音楽鑑賞のプラグイン管理）。`found` は見つかった候補の数、
    /// `skipped` は探さなかったフォルダーの数、`on_add` はエフェクトを開く。
    pub fn render_scan_result(
        &self,
        lang: Lang,
        found: usize,
        skipped: usize,
        on_add: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Option<impl IntoElement> {
        let next_step = |key| {
            div().text_sm().child(core_with(
                lang,
                key,
                &[
                    ("refresh", &core(lang, keys::VST_REFRESH)),
                    ("folders", &core(lang, keys::SCAN_FOLDERS)),
                ],
            ))
        };
        Some(
            match rack::scan_result(self.scan, found, self.failures.len(), skipped)? {
                ScanResult::Found(count) => div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(core_with(lang, keys::SCAN_FOUND, &[("count", &count)]))
                    .child(
                        Button::new("vst-add-in-effects")
                            .label(core(lang, keys::SCAN_ADD_IN_EFFECTS))
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| on_add(window, cx)),
                    ),
                ScanResult::NoneInstalled => next_step(keys::SCAN_NONE_INSTALLED),
                ScanResult::CheckFolders => next_step(keys::SCAN_CHECK_FOLDERS),
            },
        )
    }

    /// 読み込めなかった VST の一覧。1つずつ調べ直せる（スキャン中は押せない）。無ければ出さない。
    pub fn render_failures(&self, lang: Lang, send: OnCommand) -> Option<impl IntoElement> {
        if self.failures.is_empty() {
            return None;
        }
        let scanning = self.scanning();
        let rows = self.failures.iter().enumerate().map(|(index, failure)| {
            let (reason, detail) = failure_reason(&failure.reason);
            let retry = {
                let send = send.clone();
                let path = failure.path.clone();
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    send(Command::RetryPluginScan(path.clone()), cx)
                }
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .rounded(px(color::radius("sm")))
                .bg(color::background())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(failure.name.clone()),
                        )
                        .child(
                            Button::new(SharedString::from(format!("vst-retry-{index}")))
                                .label(core(lang, keys::WORKSPACE_RETRY))
                                .outline()
                                .small()
                                .accessibility_label(core_with(
                                    lang,
                                    keys::VST_FAILED_RETRY_NAMED,
                                    &[("name", &failure.name)],
                                ))
                                .disabled(scanning)
                                .on_click(retry),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().min_w_0().text_sm().child(core(lang, reason)))
                        // 技術的な原文は ⓘ の奥に置く（DESIGN 6）。
                        .when_some(detail, |this, detail| {
                            this.child(crate::part::hint(
                                format!("vst-failure-{index}"),
                                lang,
                                crate::obs_text::original(lang, detail),
                            ))
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(color::muted())
                        .child(failure.path.clone()),
                )
        });
        Some(
            card(
                core(lang, keys::VST_FAILED_TITLE),
                div(),
                div().flex().flex_col().gap_2().children(rows),
            )
            .icon(IconName::TriangleAlert),
        )
    }
}

/// 読み込めなかった理由（「分類: 詳しい内容」）を、分類の文言と詳しい内容に分ける。
fn failure_reason(reason: &str) -> (&'static str, Option<&str>) {
    let (kind, detail) = match reason.split_once(": ") {
        Some((kind, detail)) => (kind, Some(detail)),
        None => (reason, None),
    };
    let key = match kind {
        "crashed" => keys::VST_FAILED_CRASHED,
        "timed_out" => keys::VST_FAILED_TIMED_OUT,
        "load_failed" => keys::VST_FAILED_LOAD,
        "no_factory" => keys::VST_FAILED_NO_FACTORY,
        "invalid_output" => keys::VST_FAILED_INVALID_OUTPUT,
        "spawn_failed" => keys::VST_FAILED_SPAWN,
        "legacy_blacklisted" => keys::VST_FAILED_LEGACY,
        _ => keys::VST_FAILED_UNKNOWN,
    };
    (key, detail)
}

/// 選んだ候補の詳細：メーカー・バージョン・種類・場所と、あればクラス ID。
fn candidate_details(candidate: &Candidate, lang: Lang) -> Div {
    let known = |value: &str| {
        if value.is_empty() {
            core(lang, keys::VST_DETAIL_UNKNOWN).to_owned()
        } else {
            value.to_owned()
        }
    };
    let category = candidate.category.as_deref().unwrap_or_default();
    let rows = [
        (keys::VST_DETAIL_VENDOR, known(&candidate.vendor)),
        (keys::VST_DETAIL_VERSION, known(&candidate.version)),
        (
            keys::VST_DETAIL_CATEGORY,
            known(&category.replace('|', " / ")),
        ),
        (keys::VST_DETAIL_PATH, candidate.path.clone()),
    ]
    .into_iter()
    .chain(
        candidate
            .class_id
            .clone()
            .map(|class_id| (keys::VST_DETAIL_CLASS, class_id)),
    );
    div()
        .flex()
        .flex_col()
        .gap_1()
        .text_xs()
        .children(rows.map(|(label, value)| {
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(px(DETAIL_LABEL_WIDTH))
                        .text_color(color::muted())
                        .child(core(lang, label)),
                )
                .child(div().flex_1().min_w_0().child(value))
        }))
}

/// 詳細の項目名の幅（日英の項目名がどれも1行で収まる）。
const DETAIL_LABEL_WIDTH: f32 = 80.;

/// 並びの1枠。1段目は番号・名前（OFF・ミュートの札）・ON/OFF、2段目は編集・上へ・下へ・削除、3段目は音量とミュート。
/// 1024 幅の2列（1列 約 320px）でも名前が読めるよう、1段目には名前と ON/OFF だけを置く。
fn row(
    slot: &Slot,
    gain: Option<&Level>,
    index: usize,
    last: bool,
    look: Look<'_>,
    order: Rc<[String]>,
    send: OnCommand,
) -> impl IntoElement {
    let Look {
        ops,
        locked,
        lang,
        favoriting,
    } = look;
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
        // 読めている VST の場所は ⓘ の奥に置く（読めていない VST は、下の行に常に出す）。
        .when(loaded, |this| {
            this.child(crate::part::hint(
                format!("{prefix}-path-{}", slot.id),
                lang,
                slot.path().to_owned(),
            ))
        })
        .when_some(favoriting, |this, favoriting| {
            let starred = rack::is_favorite(favoriting.favorites, slot.path());
            let label = core(
                lang,
                if starred {
                    keys::VST_FAVORITE_REMOVE
                } else {
                    keys::VST_FAVORITE_ADD
                },
            );
            // 読み上げは、どの VST の印かが分かる名前にする。
            let named_label = core_with(
                lang,
                if starred {
                    keys::VST_FAVORITE_REMOVE_NAMED
                } else {
                    keys::VST_FAVORITE_ADD_NAMED
                },
                &[("name", &name)],
            );
            let on_toggle = favoriting.on_toggle.clone();
            let path = slot.path().to_owned();
            this.child(
                Button::new(SharedString::from(format!("{prefix}-favorite-{}", slot.id)))
                    .when(starred, |button| {
                        button
                            .outline()
                            .border_color(color::warning().opacity(0.6))
                            .bg(color::warning().opacity(0.14))
                            .child(
                                div()
                                    .text_color(color::warning())
                                    .font_weight(FontWeight::BOLD)
                                    .child("★"),
                            )
                    })
                    .when(!starred, |button| {
                        button
                            .ghost()
                            .child(div().text_color(color::muted()).child("☆"))
                    })
                    .small()
                    .tooltip(label)
                    .accessibility_label(SharedString::from(named_label))
                    .on_click(move |_, window, cx| on_toggle(&path, window, cx)),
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
        .relative()
        .rounded(px(crate::color::radius("sm")))
        // 並びはカードの中に置くので、枠を重ねず地の色の面で1つずつ区切る（DESIGN 5.1）。
        .bg(color::background())
        .child(top)
        .when(!loaded, |this| {
            this.child(
                div()
                    .pl(px(INDENT))
                    .min_w_0()
                    .text_xs()
                    .text_color(color::muted())
                    .child(slot.path().to_owned()),
            )
        })
        .child(tools)
        .when_some(gain, |this, gain| {
            this.child(volume(slot, gain, look, send.clone()))
        })
        .when(!locked, |this| {
            this.child(drop_target(index, order, ops, send.clone()))
        })
        .context_menu(move |popup, _, _| {
            // メニューは行の描画のあとも残るので、借りたお気に入りは持ち込まない。
            let look = Look {
                ops,
                locked,
                lang,
                favoriting: None,
            };
            menu.build(popup, look, send.clone())
        })
}

/// つまみ（16px）・間（8px）・番号（20px）・間（8px）。2段目と音量を名前にそろえる字下げ。
const INDENT: f32 = 52.;

/// 落とす先が枠の上下へ広がる幅。並びの間（`gap_2` の 8px）の半分で、隣の枠の落とす先と重ならない。
const REACH: f32 = 4.;

/// 枠に重ねる落とす先（枠と、上下の間の半分）。ほかの枠のつまみを持って重ねると、落とせば入る側の縁
/// （`rack::drops_below`）に、主の色の 2px の線を引く。線は並びの間に出るので、枠の中身を動かさない。
/// 側は今の並び `order` での位置で決める（エンジンも落としたときに ID から今の位置を引き直す）。
/// 当たりの箱は下の操作を塞がない（gpui-pre の `HitboxBehavior::Normal`）。
fn drop_target(index: usize, order: Rc<[String]>, ops: Ops, send: OnCommand) -> impl IntoElement {
    let prefix = ops.prefix;
    let over = order.clone();
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(-REACH))
        .bottom(px(-REACH))
        .can_drop(move |dragged, _, _| {
            dragged.downcast_ref::<Dragged>().is_some_and(|dragged| {
                dragged.prefix == prefix && rack::drops_below(&order, &dragged.id, index).is_some()
            })
        })
        .drag_over::<Dragged>(move |style, dragged, _, _| {
            let style = if rack::drops_below(&over, &dragged.id, index) == Some(true) {
                style.border_b_2()
            } else {
                style.border_t_2()
            };
            style.border_color(color::primary())
        })
        .on_drop(move |dragged: &Dragged, _, cx| send((ops.place)(dragged.id.clone(), index), cx))
}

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
fn grip(slot: &Slot, look: Look<'_>) -> impl IntoElement {
    let Look {
        ops, locked, lang, ..
    } = look;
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
    fn build(&self, popup: PopupMenu, look: Look<'_>, send: OnCommand) -> PopupMenu {
        let Look {
            ops, locked, lang, ..
        } = look;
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
fn volume(slot: &Slot, gain: &Level, look: Look<'_>, send: OnCommand) -> impl IntoElement {
    let Look { ops, lang, .. } = look;
    let name = slot.name.as_str();
    let named = |key| core_with(lang, key, &[("arg0", &name)]);
    let command = (ops.mute)(slot.id.clone(), !slot.muted);
    div().pl(px(INDENT)).child(
        gain.row(lang, named(keys::VST_GAIN_NAMED), crate::part::percent)
            .trailing(
                crate::part::mute(
                    SharedString::from(format!("{}-mute-{}", ops.prefix, slot.id)),
                    lang,
                    slot.muted,
                    crate::part::Muting::Vst(name),
                )
                .on_click(move |_, _, cx| send(command.clone(), cx)),
            ),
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

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性まで持ち込むので、使う物だけを入れる。
    use super::{failure_reason, vacant_title};
    use crate::color;
    use crate::i18n::keys;
    use auralyn_ui_model::rack::Vacant;
    use vst_host_lib::vst_host::catalog::FailureKind;

    /// 2列になったばかりの幅の並びの行に、溝の最小幅と値が入らないと、右へはみ出す（#1074）。
    #[test]
    fn the_narrowest_rack_row_fits_the_volume_slider() {
        /// 区画の枠線と、枠の左右の余白（`px_3`）。
        const PANEL_BORDER: f32 = 1.;
        const SLOT_PADDING: f32 = 12.;
        let edges = color::space("inset").as_f32() + PANEL_BORDER + SLOT_PADDING;
        let row = color::width("column").as_f32() - 2. * edges - super::INDENT;
        assert!(
            crate::part::LEVEL_ROW_MIN <= row,
            "{} > {row}",
            crate::part::LEVEL_ROW_MIN
        );
    }

    #[test]
    fn a_rack_still_loading_does_not_say_there_are_no_vsts() {
        assert_eq!(vacant_title(Vacant::Loading), keys::VST_LOADING);
        assert_eq!(vacant_title(Vacant::Empty), keys::VST_EMPTY);
    }

    #[test]
    fn every_failure_kind_has_its_own_text_and_keeps_the_detail() {
        let kinds = [
            FailureKind::Crashed,
            FailureKind::TimedOut,
            FailureKind::LoadFailed,
            FailureKind::NoFactory,
            FailureKind::InvalidOutput,
            FailureKind::SpawnFailed,
            FailureKind::LegacyBlacklisted,
        ];
        let mut seen = vec![keys::VST_FAILED_UNKNOWN];
        for kind in kinds {
            let name = serde_json::to_value(kind).unwrap();
            let name = name.as_str().unwrap();
            let (key, detail) = failure_reason(name);
            assert!(!seen.contains(&key), "{name}");
            assert_eq!(detail, None);
            seen.push(key);
        }
        assert_eq!(
            failure_reason("timed_out: 30s: more"),
            (keys::VST_FAILED_TIMED_OUT, Some("30s: more"))
        );
        assert_eq!(failure_reason("unknown"), (keys::VST_FAILED_UNKNOWN, None));
    }
}

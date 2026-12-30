//! 窓の外枠。左のレール（行き先）と、中央の先頭の帯（音声の状態と、開始・停止）。
//! ヘルプの入口と経過時間・経路の表示は、それぞれの画面を作るときに足す。

use std::rc::Rc;

use auralyn_ui_model::live_modes::Chip;
use auralyn_ui_model::session::Phase;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::Button;
use crate::i18n::{core, core_with, keys, Lang};

/// レールの幅（76px）。右の線と左右の余白を含む。
pub(crate) const RAIL_WIDTH: f32 = 76.;
/// レールの右の線の太さと、左右の余白。
const RAIL_BORDER: f32 = 1.;
const RAIL_INSET_X: f32 = 2.;
/// レールの1項目の高さ（`h-14`）。
const RAIL_ITEM_HEIGHT: f32 = 56.;
/// レールの1項目のボタンの左右の余白。部品の既定（10px）を外し、レールの中の幅をすべて名前に使う。
const RAIL_ITEM_PADDING_X: f32 = 0.;
/// 子の列の幅と、1項目の高さ。
pub(crate) const SUBNAV_WIDTH: f32 = 168.;
const SUBNAV_ITEM_HEIGHT: f32 = 34.;
/// 帯の高さ（`h-12`）。
const BAND_HEIGHT: f32 = 48.;

/// 行き先。並びはレールの上からの順。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Sound,
    Vst,
    Connect,
    Settings,
}

/// レールの上から順に割り当てるキー（`bind_keys` と同じ並び）。
const PAGE_KEYS: [&str; 5] = ["Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5"];

impl Page {
    const ALL: [Page; 5] = [
        Page::Home,
        Page::Sound,
        Page::Vst,
        Page::Connect,
        Page::Settings,
    ];

    /// 音楽鑑賞は3画面。接続は設定の中、VST はエフェクトの中にある。
    const MUSIC: [Page; 3] = [Page::Home, Page::Sound, Page::Settings];

    /// レールに並べる行き先と、その行き先へ移るキー。
    fn rail_entries(music: bool) -> impl Iterator<Item = (Page, &'static str)> {
        let pages: &'static [Page] = if music { &Self::MUSIC } else { &Self::ALL };
        pages.iter().copied().zip(PAGE_KEYS)
    }

    fn id(self) -> &'static str {
        match self {
            Page::Home => "rail-home",
            Page::Sound => "rail-sound",
            Page::Vst => "rail-vst",
            Page::Connect => "rail-connect",
            Page::Settings => "rail-settings",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Page::Home => IconName::House,
            Page::Sound => IconName::AudioLines,
            Page::Vst => IconName::Puzzle,
            Page::Connect => IconName::Cable,
            Page::Settings => IconName::Settings,
        }
    }

    /// レールに出す短い名前。音楽鑑賞では、音づくりの場所を「エフェクト」と呼ぶ。
    pub fn label(self, lang: Lang, music: bool) -> &'static str {
        core(
            lang,
            match self {
                Page::Home => keys::RAIL_HOME,
                Page::Sound if music => keys::RAIL_EFFECTS,
                Page::Sound => keys::RAIL_SOUND,
                Page::Vst => keys::RAIL_VST,
                Page::Connect => keys::RAIL_CONNECT,
                Page::Settings => keys::RAIL_SETTINGS,
            },
        )
    }

    /// 読み上げとツールチップとページの題名の名前。接続だけ、短い名前では中身が伝わらないので補う。
    pub fn name(self, lang: Lang, music: bool) -> &'static str {
        match self {
            Page::Connect => core(lang, keys::RAIL_CONNECT_NAME),
            page => page.label(lang, music),
        }
    }
}

actions!(
    auralyn,
    [GoHome, GoSound, GoVst, GoConnect, GoSettings, OpenHelp]
);

/// 画面の中のキー（#985）。行き先はレールの並びの順に Ctrl+1〜5（音楽鑑賞は Ctrl+1〜3）、F1 はヘルプ。
/// 音楽鑑賞で Ctrl+3〜5 が指す先は `MainView::handle_keys` が決める。
/// 範囲を付けない割り当ては、gpui-pre 0.3.14 では部品の範囲つきの割り当てより先に試される（深さが最大の扱い）。
/// Esc は選ぶ欄・小窓・入力欄が使うので結ばない（結ぶと部品の Esc が効かなくなる）。お知らせを閉じる Esc は、部品が受けなかったものをキーの観察で拾う（`MainView::new`）。
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-1", GoHome, None),
        KeyBinding::new("ctrl-2", GoSound, None),
        KeyBinding::new("ctrl-3", GoVst, None),
        KeyBinding::new("ctrl-4", GoConnect, None),
        KeyBinding::new("ctrl-5", GoSettings, None),
        KeyBinding::new("f1", OpenHelp, None),
    ]);
}

/// 画面の中のキーの一覧：名前とキー。設定の画面に出す（レールに出る行き先だけ）。
pub fn app_keys(lang: Lang, music: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    Page::rail_entries(music)
        .map(move |(page, key)| (page.name(lang, music), key))
        .chain([
            (core(lang, keys::RAIL_HELP), "F1"),
            (core(lang, keys::APP_KEYS_VALUE), "Enter / Esc"),
            (core(lang, keys::APP_KEYS_NOTICE), "Esc"),
        ])
}

/// 左のレール。窓の高さいっぱいで、縦にはスクロールしない。下の端に、ヘルプの入口を置く。
/// `help` はヘルプを開いているか（そのときは設定でなくヘルプを今の行き先として示す）。
/// `music` は音楽鑑賞の使い道（行き先が3つになる）。
pub fn rail(
    current: Page,
    help: bool,
    music: bool,
    lang: Lang,
    on_select: impl Fn(Page, &mut Window, &mut App) + 'static,
    on_help: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    div()
        .id("rail")
        .role(Role::Navigation)
        .aria_label(core(lang, keys::RAIL_LABEL))
        .w(px(RAIL_WIDTH))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .py_2()
        .px(px(RAIL_INSET_X))
        .gap_1()
        .border_r(px(RAIL_BORDER))
        .border_color(color::border())
        // 面は3段（地・カード・ポップアップ）。レールは地の色にして、カードと明るさで分ける（DESIGN 5.1）。
        .bg(color::background())
        .children(Page::rail_entries(music).map(|(page, key)| {
            let on_select = on_select.clone();
            rail_item(
                page.id(),
                page.icon(),
                page.label(lang, music),
                page.name(lang, music),
                Some(key),
                page == current && !help,
            )
            .on_click(move |_, window, cx| on_select(page, window, cx))
        }))
        .child(div().flex_1())
        .child(
            rail_item(
                "rail-help",
                IconName::LifeBuoy,
                core(lang, keys::RAIL_HELP),
                core(lang, keys::RAIL_HELP),
                Some("F1"),
                help,
            )
            .on_click(move |_, window, cx| on_help(window, cx)),
        )
}

/// レールの1項目。今の行き先は塗り・太字・アイコンの色で示す（色だけで伝えない）。
fn rail_item(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    name: &'static str,
    shortcut: Option<&'static str>,
    active: bool,
) -> Button {
    let tip = match shortcut {
        Some(keys) => Some(format!("{name}  {keys}")),
        None => (name != label).then(|| name.to_owned()),
    };
    Button::new(id)
        .ghost()
        .selected(active)
        .accessibility_label(name)
        .when_some(tip, |this, tip| this.tooltip(tip))
        .w_full()
        .h(px(RAIL_ITEM_HEIGHT))
        // 名前は省かずに1行で出す（収まるかは試験で確かめる）。
        .px(px(RAIL_ITEM_PADDING_X))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_0p5()
                .text_xs()
                .when(active, |this| this.font_weight(FontWeight::BOLD))
                .text_color(if active {
                    color::foreground()
                } else {
                    color::muted()
                })
                .child(
                    Icon::new(icon)
                        .size_6()
                        .when(active, |this| this.text_color(color::primary())),
                )
                .child(label),
        )
}

/// 今の行き先の中の子（音づくり・設定）。名前は訳したもの。
pub struct Children {
    pub labels: Vec<&'static str>,
    pub selected: usize,
}

/// レールの右に出す、今の行き先の中の子の列。行き先を開くたびに、ページと同じく不透明度だけで出す（`epoch`、`part::fade`）。
pub fn subnav(
    title: &'static str,
    children: Children,
    epoch: u64,
    on_child: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_child = Rc::new(on_child);
    div()
        .id("subnav")
        .role(Role::Navigation)
        .aria_label(title)
        .w(px(SUBNAV_WIDTH))
        .flex_none()
        .h_full()
        .border_r_1()
        .border_color(color::border())
        .child(crate::part::fade(
            ElementId::NamedInteger("subnav".into(), epoch),
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .px_2()
                .py_3()
                // 行き先の名前は中央のページの題名に出すので、ここでは読み上げの名前だけにする。
                .children(
                    children
                        .labels
                        .into_iter()
                        .enumerate()
                        .map(|(index, label)| {
                            let chosen = index == children.selected;
                            let on_child = on_child.clone();
                            Button::new(("subnav", index))
                                .ghost()
                                .selected(chosen)
                                .accessibility_label(label)
                                .w_full()
                                .h(px(SUBNAV_ITEM_HEIGHT))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_sm()
                                        .when(chosen, |this| {
                                            this.font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color::foreground())
                                        })
                                        .when(!chosen, |this| this.text_color(color::muted()))
                                        .child(label),
                                )
                                .on_click(move |_, window, cx| on_child(index, window, cx))
                        }),
                ),
        ))
}

/// 帯の入出力の機器名（入力・出力）。
pub enum Route {
    /// 音が流れている経路。
    Flowing([SharedString; 2]),
    /// 止まっている間の、開始で使う経路。薄く出す。
    Next([SharedString; 2]),
}

/// 中央の先頭の帯。状態の札、経過時間（音声が動いている間だけ渡す。場所は常に取る）、歌・雑談や操作ロックの札、入出力の機器名、開始・停止のボタン。
/// ボタンは今の状態で決まる（未設定・停止中なら開始、実行中なら停止）。
/// `on_open_muted` は音を消している VST があるときだけ渡す（押すとその VST を開く）。
pub struct Band {
    pub phase: Phase,
    /// 開始を主ボタンにするか。主な開始がページ側にあるときは false。
    pub primary: bool,
    /// 経過時間の欄を出すか（配信・通話では常設し、音楽鑑賞では省いて経路を広く見せる）。
    pub show_elapsed: bool,
    pub music: bool,
    pub elapsed: Option<SharedString>,
    pub preset: PresetChip,
    pub badges: Vec<SharedString>,
    pub route: Option<Route>,
    pub lang: Lang,
}

/// 止まっている間の経過時間の印（時:分:秒の形）。
const ELAPSED_IDLE: &str = "\u{2014}:\u{2014}:\u{2014}";

/// `on_voice_check` は声を扱う使い道のときだけ渡す（押すと音づくりのボイスチェックを開く）。
pub fn band(
    band: Band,
    on_open_muted: Option<impl Fn(&mut Window, &mut App) + 'static>,
    on_voice_check: Option<impl Fn(&mut Window, &mut App) + 'static>,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let Band {
        phase,
        primary,
        show_elapsed,
        music,
        elapsed,
        preset,
        badges,
        route,
        lang,
    } = band;
    div()
        .id("band")
        .role(Role::Region)
        .aria_label(core(lang, keys::BAND_LABEL))
        .h(px(BAND_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .border_b_1()
        .border_color(color::border())
        .child(status_chip(phase, music, lang))
        .when(show_elapsed, |this| {
            this.child(
                div()
                    .id("band-elapsed")
                    .flex_none()
                    .w(color::width("clock"))
                    .text_sm()
                    .text_color(color::muted())
                    .map(|this| {
                        let what = core(lang, keys::BAND_ELAPSED);
                        match elapsed {
                            Some(elapsed) => this
                                .aria_label(format!("{what} {elapsed}"))
                                .tooltip(move |window, cx| Tooltip::new(what).build(window, cx))
                                .child(elapsed),
                            // 止まっている間も時計の場所を空けたままにせず、低いコントラストの印で埋める（監査 S4）。
                            // 印の文字は読ませず、名前だけを読む。
                            None => this
                                .role(Role::Label)
                                .aria_label(what)
                                .opacity(color::opacity("half"))
                                .child(ELAPSED_IDLE),
                        }
                    }),
            )
        })
        .child(preset_chip(preset, lang))
        .children(badges.into_iter().map(badge))
        .when_some(on_open_muted, |this, on_open| {
            let text = core(lang, keys::VST_MUTED_BAND);
            let hint = core(lang, keys::VST_MUTED_OPEN);
            this.child(
                crate::part::alert_pill("band-vst-muted", text)
                    .aria_label(format!("{text} · {hint}"))
                    .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                    .on_click(move |_, window, cx| on_open(window, cx)),
            )
        })
        .child(
            div()
                .id("band-route")
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .text_sm()
                .text_color(color::muted())
                // 細い窓では切れるので、ツールチップで全部を出す。どこへ出しているかが残るよう、入力から先に省く。
                .when_some(route, |this, route| {
                    let whole = |[input, output]: &[SharedString; 2]| format!("{input} → {output}");
                    let (full, [input, output]) = match route {
                        Route::Flowing(route) => (whole(&route), route),
                        Route::Next(route) => (
                            core_with(lang, keys::BAND_NEXT_ROUTE, &[("route", &whole(&route))]),
                            route,
                        ),
                    };
                    let full = SharedString::from(full);
                    this.aria_label(full.clone())
                        .child(div().min_w_0().truncate().child(input))
                        .child(
                            div()
                                .flex_none()
                                .max_w_full()
                                .truncate()
                                .child(format!("\u{a0}→ {output}")),
                        )
                        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                }),
        )
        .when_some(on_voice_check, |this, on_open| {
            this.child(
                Button::new("band-voice-check")
                    .outline()
                    .icon(IconName::Headphones)
                    // 細い窓でも経路を残せるよう、アイコンだけにして名前はツールチップと読み上げで出す。
                    .accessibility_label(core(lang, keys::VOICE_TITLE))
                    .tooltip(core(lang, keys::VOICE_TITLE))
                    .on_click(move |_, window, cx| on_open(window, cx)),
            )
        })
        .child(
            // 止まっているときの開始は主な操作なので目立たせる。止めるボタンは短い札にし、説明はツールチップへ。
            Button::new("band-control")
                .label(button_label(phase, lang))
                .when(primary, |this| this.primary())
                .when(!primary, |this| this.outline())
                .when(phase == Phase::Running, |this| {
                    // 音を止める操作なので、危険の色の枠線で見分ける（DESIGN 5.2）。確認は挟まない。
                    this.danger()
                        .border_color(color::stop_border())
                        .accessibility_label(core(lang, keys::STOP_NAMED))
                        .tooltip(core(lang, keys::STOP))
                })
                .loading(phase.busy())
                .disabled(phase.busy())
                .on_click(move |_, window, cx| on_press(window, cx)),
        )
}

pub type OnPick = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type OnManage = Rc<dyn Fn(&mut Window, &mut App)>;

/// 帯のプリセットの札。`items` は一覧（名前・VST を含むか・選べるか）。
pub struct PresetChip {
    pub chip: Chip,
    pub items: Vec<PresetItem>,
    pub on_pick: OnPick,
    /// 音づくりのプリセットを開く。
    pub on_manage: OnManage,
}

pub struct PresetItem {
    pub name: String,
    pub vst: bool,
    pub enabled: bool,
}

/// 札の幅は固定する（名前が変わっても帯のほかの部品が動かない）。長い名前は省き、全文はツールチップに出す。
fn preset_chip(preset: PresetChip, lang: Lang) -> impl IntoElement {
    let PresetChip {
        chip,
        items,
        on_pick,
        on_manage,
    } = preset;
    let button = |label: SharedString| {
        Button::new("band-preset")
            .label(label.clone())
            .icon(IconName::Layers)
            .outline()
            .xsmall()
            .w_full()
            .tooltip(label.clone())
            .accessibility_label(core_with(
                lang,
                keys::PRESET_BAND_NAMED,
                &[("name", &label)],
            ))
    };
    let slot = div().flex_none().w(px(PRESET_CHIP_WIDTH));
    match chip {
        Chip::Add | Chip::Failed => {
            let failed = chip == Chip::Failed;
            let label = core(
                lang,
                if failed {
                    keys::PRESET_BAND_FAILED
                } else {
                    keys::PRESET_BAND_ADD
                },
            );
            // 外側の文字色はボタンが自分の色で上書きするので、ボタンの種類ごと注意の色にする（#1073）。
            slot.child(
                button(label.into())
                    .when(failed, |this| this.warning())
                    .on_click(move |_, window, cx| on_manage(window, cx)),
            )
        }
        Chip::Current { .. } | Chip::Choose | Chip::Switching(_) => {
            let (label, current, dim) = match &chip {
                Chip::Current { name, stopped } => (name.clone(), Some(name.clone()), *stopped),
                Chip::Switching(name) => (
                    crate::modes::switching_label(lang, name.as_deref().unwrap_or_default()),
                    None,
                    false,
                ),
                _ => (core(lang, keys::PRESET_BAND_CHOOSE).to_owned(), None, false),
            };
            let switching = matches!(chip, Chip::Switching(_));
            let items = Rc::new(items);
            // 半分まで薄めると名前が 4.5:1 を下回るので、`press` の段までにする（#1072）。
            slot.when(dim, |this| this.opacity(color::opacity("press")))
                .child(button(label.into()).dropdown_caret(true).dropdown_menu(
                    move |popup, _, _| {
                        let popup = items.iter().fold(popup, |popup, item| {
                            let on_pick = on_pick.clone();
                            let name = item.name.clone();
                            popup.item(
                                PopupMenuItem::new(item.name.clone())
                                    .when(item.vst, |this| this.icon(IconName::Puzzle))
                                    .checked(current.as_deref() == Some(item.name.as_str()))
                                    .disabled(switching || !item.enabled)
                                    .on_click(move |_, window, cx| {
                                        on_pick(name.clone(), window, cx)
                                    }),
                            )
                        });
                        let on_manage = on_manage.clone();
                        popup.separator().item(
                            PopupMenuItem::new(core(lang, keys::PRESET_BAND_MANAGE))
                                .on_click(move |_, window, cx| on_manage(window, cx)),
                        )
                    },
                ))
        }
    }
}

/// 帯のプリセットの札の幅（px）。
const PRESET_CHIP_WIDTH: f32 = 148.;

fn badge(text: SharedString) -> impl IntoElement {
    div()
        .flex_none()
        .px_2()
        .rounded_full()
        .border_1()
        .border_color(color::border())
        .text_xs()
        .child(text)
}

/// 帯の札の、音声の状態の呼び名。音楽鑑賞では「音声」を付けずに停止を呼ぶ（DESIGN の用語の表）。
fn status_label(phase: Phase, music: bool, lang: Lang) -> &'static str {
    core(
        lang,
        match phase {
            Phase::Unconfigured => keys::STATUS_UNCONFIGURED,
            Phase::Stopped if music => keys::STATUS_STOPPED_MUSIC,
            Phase::Stopped => keys::STATUS_STOPPED,
            Phase::Launching => keys::LAUNCHING,
            Phase::Starting => keys::STARTING,
            Phase::Running => keys::STATUS_RUNNING,
            Phase::Stopping => keys::STOPPING,
        },
    )
}

/// 状態の札。動いているかを、色の点と文字の両方で示す。
fn status_chip(phase: Phase, music: bool, lang: Lang) -> impl IntoElement {
    let dot = match phase {
        Phase::Running => color::success(),
        // 設定済みで止まっているのが、配信者にとって危ない状態。未設定は故障ではないので中立にする（DESIGN 6）。
        Phase::Stopped => color::meter_danger(),
        _ => color::muted(),
    };
    let text = status_label(phase, music, lang);
    div()
        .id("status")
        .role(Role::Status)
        .flex_none()
        .flex()
        .items_center()
        .gap_1p5()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .aria_label(text)
        .child(div().size_2().rounded_full().bg(dot))
        .child(text)
}

fn button_label(phase: Phase, lang: Lang) -> &'static str {
    core(
        lang,
        match phase {
            Phase::Unconfigured | Phase::Stopped => keys::START,
            Phase::Launching => keys::LAUNCHING,
            Phase::Starting => keys::STARTING,
            Phase::Running => keys::STOP_SHORT,
            Phase::Stopping => keys::STOPPING,
        },
    )
}

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性まで持ち込むので、使う物だけを入れる。
    use super::{app_keys, Page, RAIL_BORDER, RAIL_INSET_X, RAIL_ITEM_PADDING_X, RAIL_WIDTH};
    use crate::i18n::{core, keys, Lang};
    use crate::typeface;
    use gpui_kit::FontWeight;

    /// レールの1項目の中で名前に使える幅。
    const RAIL_NAME_WIDTH: f32 =
        RAIL_WIDTH - RAIL_BORDER - 2. * RAIL_INSET_X - 2. * RAIL_ITEM_PADDING_X;
    /// 名前の字の大きさ（`text_xs` は 0.75rem、rem は部品の既定の 16px）。
    const TEXT_XS: f32 = 12.;

    /// 今の行き先は太字になる。どの行き先も今の行き先になりうるので、すべて太字で測る。
    #[test]
    fn every_rail_name_fits_the_rail_in_bold() {
        for lang in [Lang::Ja, Lang::En] {
            for music in [false, true] {
                let names = Page::rail_entries(music)
                    .map(|(page, _)| page.label(lang, music))
                    .chain([core(lang, keys::RAIL_HELP)]);
                for name in names {
                    let width = typeface::width(name, TEXT_XS, FontWeight::BOLD);
                    assert!(
                        width <= RAIL_NAME_WIDTH,
                        "{lang:?} のレールの名前「{name}」は太字で {width:.1}px あり、レールの {RAIL_NAME_WIDTH}px に収まりません"
                    );
                }
            }
        }
    }

    /// 声は5画面、音楽鑑賞は3画面。設定に出すキーの一覧は、レールの並びと同じにする。
    #[test]
    fn the_key_list_follows_the_rail_of_each_purpose() {
        for lang in [Lang::Ja, Lang::En] {
            for (music, pages) in [
                (false, &Page::ALL[..]),
                (true, &[Page::Home, Page::Sound, Page::Settings][..]),
            ] {
                let listed: Vec<_> = app_keys(lang, music)
                    .filter(|(_, key)| key.starts_with("Ctrl+"))
                    .collect();
                let expected: Vec<_> = pages
                    .iter()
                    .zip(["Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5"])
                    .map(|(page, key)| (page.name(lang, music), key))
                    .collect();
                assert_eq!(listed, expected);
                assert!(app_keys(lang, music).any(|(_, key)| key == "F1"));
            }
            assert_eq!(
                Page::Sound.label(lang, true),
                core(lang, keys::RAIL_EFFECTS)
            );
            assert_eq!(Page::Sound.label(lang, false), core(lang, keys::RAIL_SOUND));
        }
    }
}

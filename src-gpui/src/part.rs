//! 画面どうしで同じ形の部品：見出しつきの区画と、補足の文、ファイルの窓。画面からエンジンへの命令の送り口。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::engine::Command;
use crate::i18n::{core, keys, Lang};

/// 画面の操作は、エンジンへの命令としてそのまま送る。
pub type OnCommand = Rc<dyn Fn(Command, &mut App)>;

/// 見出し（と右の部品）・中身の区画。`title` は訳した文言。右に何も置かないときは `div()` を渡す。
pub fn card(title: &'static str, trailing: impl IntoElement, body: impl IntoElement) -> Card {
    Card::new(title, body).trailing(trailing)
}

/// 見出しつきの区画。見出しの前にアイコン、後ろに補足（ⓘ）を置ける。
#[derive(IntoElement)]
pub struct Card {
    icon: Option<IconName>,
    title: &'static str,
    hint: Option<(Lang, SharedString)>,
    trailing: Option<AnyElement>,
    fold: Option<Fold>,
    body: AnyElement,
}

/// 区画を畳んでいるか。区画を持つ画面が覚え、見出しの ∨/∧ で切り替える。
/// `opened` は開いた回数で、開くたびに中身をふわっと出すのに使う。
#[derive(Clone, Default)]
pub struct Fold {
    open: Rc<Cell<bool>>,
    opened: Rc<Cell<u64>>,
}

impl Fold {
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn set(&self, open: bool) {
        if open && !self.open.get() {
            self.opened.set(self.opened.get() + 1);
        }
        self.open.set(open);
    }
}

/// 開いた区画の中身が出てくる時間と、下から上がる量。画面を開いたときも同じ動きにする。
pub const REVEAL: Duration = Duration::from_millis(220);
pub const REVEAL_RISE: f32 = 8.;

/// 画面の中で切り替わる部分（入力の種類・開いた欄）の動き。画面を開くときより短く、小さくする。
const SHIFT: Duration = Duration::from_millis(160);
const SHIFT_RISE: f32 = 4.;

/// 中身を下からふわっと出す。`id` が変わるたびに動き直す。
pub fn reveal<E: IntoElement + Styled + 'static>(id: ElementId, element: E) -> impl IntoElement {
    rise(id, element, REVEAL, REVEAL_RISE)
}

/// 画面の中で切り替わった部分を、控えめにふわっと出す。`id` に今の選択を含めると、選び直すたびに動く。
pub fn shift<E: IntoElement + Styled + 'static>(id: ElementId, element: E) -> impl IntoElement {
    rise(id, element, SHIFT, SHIFT_RISE)
}

fn rise<E: IntoElement + Styled + 'static>(
    id: ElementId,
    element: E,
    duration: Duration,
    distance: f32,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(duration).with_easing(ease_out_quint()),
        move |this, delta| {
            this.opacity(delta)
                .relative()
                .top(px(distance * (1. - delta)))
        },
    )
}

impl Card {
    pub fn new(title: &'static str, body: impl IntoElement) -> Self {
        Self {
            icon: None,
            title,
            hint: None,
            trailing: None,
            fold: None,
            body: body.into_any_element(),
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 見出しの横の ⓘ に出す説明（画面には文を並べない）。
    pub fn hint(mut self, lang: Lang, text: impl Into<SharedString>) -> Self {
        self.hint = Some((lang, text.into()));
        self
    }

    /// 見出しの ∨/∧ で中身を畳めるようにする。畳んでいる間も見出しと右の部品は出す。
    /// `attention`（注意・失敗が出ている）の間は畳まずに開いたままにし、∨/∧ も出さない。
    pub fn fold(mut self, fold: &Fold, attention: bool) -> Self {
        self.fold = (!attention).then(|| fold.clone());
        self
    }

    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let title = self.title;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(color::radius("card")))
            .border_1()
            .border_color(color::border())
            .bg(color::card())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .when_some(self.icon, |this, icon| {
                                this.child(Icon::new(icon).text_color(color::muted()))
                            })
                            .child(
                                div()
                                    .id(SharedString::new_static(title))
                                    .role(Role::Heading)
                                    .aria_level(2)
                                    .aria_label(title)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .when_some(self.hint, |this, (lang, text)| {
                                this.child(div().flex_none().child(hint(
                                    format!("{title}-hint"),
                                    lang,
                                    text,
                                )))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(self.trailing)
                            .min_w_0()
                            .when_some(self.fold.clone(), |this, fold| {
                                let open = fold.is_open();
                                this.child(
                                    Button::new(SharedString::from(format!("{title}-fold")))
                                        .ghost()
                                        .xsmall()
                                        .icon(if open {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        })
                                        .accessibility_label(title)
                                        .aria_expanded(open)
                                        .on_click(move |_, window, _| {
                                            fold.set(!fold.is_open());
                                            window.refresh();
                                        }),
                                )
                            }),
                    ),
            )
            .map(|this| match &self.fold {
                None => this.child(self.body),
                Some(fold) if fold.is_open() => this.child(reveal(
                    ElementId::NamedInteger(
                        SharedString::from(format!("{title}-body")),
                        fold.opened.get(),
                    ),
                    div().child(self.body),
                )),
                Some(_) => this,
            })
    }
}

/// 補足の説明。文を画面に並べず、ⓘ を押す（Enter・Space でも）と小さな窓に出す。
pub fn hint(
    id: impl Into<SharedString>,
    lang: Lang,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    let id = id.into();
    let text = text.into();
    Popover::new(id.clone())
        .trigger(
            Button::new(SharedString::from(format!("{id}-button")))
                .ghost()
                .xsmall()
                .icon(IconName::Info)
                .accessibility_label(core(lang, keys::HELP_MORE)),
        )
        .child(div().max_w(px(HINT_WIDTH)).text_sm().child(text))
}

/// ページの題名（文字の4段の一番上、20px）。区画の見出し（`Card`）より1段上の見出しにする。
pub fn page_title(text: &'static str) -> impl IntoElement {
    div()
        .id("page-title")
        .role(Role::Heading)
        .aria_level(1)
        .aria_label(text)
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// 項目名などの後ろに ⓘ を置いた行。項目名は文字の段の「本文」（14px）にそろえる。
pub fn with_hint(
    id: impl Into<SharedString>,
    lang: Lang,
    text: impl Into<SharedString>,
    label: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_sm()
        .child(div().min_w_0().child(label))
        .child(div().flex_none().child(hint(id, lang, text)))
}

/// ⓘ に出す説明をつなげる（段落の間は空行）。
pub fn paragraphs(lang: Lang, keys: &[&'static str]) -> String {
    keys.iter()
        .map(|key| core(lang, key))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// ⓘ の窓の幅の上限。長い説明も窓に収まるよう折り返す。
const HINT_WIDTH: f32 = 320.;

/// 広い窓では2列、狭くなると1列に折り返す（各列は 320〜560px）。左に主な情報、右に補助を置く。
pub fn columns(left: impl IntoElement, right: impl IntoElement) -> impl IntoElement {
    let column = |content: AnyElement| {
        div()
            .flex_1()
            .min_w(color::width("column"))
            .max_w(color::width("content"))
            .child(content)
    };
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_3()
        .child(column(left.into_any_element()))
        .child(column(right.into_any_element()))
}

/// 補足の文（小さく、薄い色）。
pub fn note(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(color::muted())
        .child(text.into())
}

/// 保存先を聞いてから `then` を呼ぶ。やめたときは何もしない。
pub fn save_as(suggested: String, cx: &mut App, then: impl FnOnce(PathBuf, &mut App) + 'static) {
    let chosen = cx.prompt_for_new_path(Path::new(""), Some(&suggested));
    cx.spawn(async move |cx| {
        if let Some(path) = picked(chosen.await) {
            cx.update(|cx| then(path, cx));
        }
    })
    .detach();
}

/// 開くファイルを1つ聞いてから `then` を呼ぶ。やめたときは何もしない。
pub fn open_file(cx: &mut App, then: impl FnOnce(PathBuf, &mut App) + 'static) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |cx| {
        let path = picked(chosen.await).and_then(|paths| paths.into_iter().next());
        if let Some(path) = path {
            cx.update(|cx| then(path, cx));
        }
    })
    .detach();
}

/// ファイルの窓の答え。やめた・窓を開けなかったときは `None`（開けなかったときは記録に残す）。
fn picked<T, E>(answer: Result<anyhow::Result<Option<T>>, E>) -> Option<T> {
    match answer {
        Ok(Ok(chosen)) => chosen,
        Ok(Err(e)) => {
            log::warn!("ファイルの窓を開けません: {e}");
            None
        }
        Err(_) => None,
    }
}

/// どれか1つを選ぶ（文が長い選択肢）。丸の印を縦に並べる。今の値が無い（分からない）ときは、どれも選ばない。
pub fn choices<T: Copy + PartialEq + 'static>(
    id: impl Into<SharedString>,
    lang: Lang,
    options: &[(T, &'static str)],
    current: Option<T>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let values: Vec<T> = options.iter().map(|(value, _)| *value).collect();
    let id: SharedString = id.into();
    RadioGroup::vertical(id)
        .selected_index(values.iter().position(|value| current == Some(*value)))
        .children(
            options
                .iter()
                .enumerate()
                .map(|(index, (_, label))| Radio::new(index).label(core(lang, label))),
        )
        .on_change(move |index, window, cx| {
            if let Some(value) = values.get(*index) {
                on_pick(*value, window, cx);
            }
        })
}

/// どれか1つを選ぶ（短い語の選択肢）。つながった切り替えにして、押すと動くボタンと見分ける。
pub fn segment<T: Copy + PartialEq + 'static>(
    id: impl Into<SharedString>,
    lang: Lang,
    options: &[(T, &'static str)],
    current: Option<T>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let options = options
        .iter()
        .map(|(value, label)| (*value, SharedString::from(core(lang, label))))
        .collect::<Vec<_>>();
    segment_of(id, options, current, on_pick)
}

/// `segment` の、表示する語をそのまま渡す形（言語の名前など、訳さない語）。
pub fn segment_of<T: Copy + PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = (T, SharedString)>,
    current: Option<T>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    segment_when(
        id,
        options
            .into_iter()
            .map(|(value, label)| (value, label, true)),
        current,
        on_pick,
    )
}

/// `segment_of` の、選べない選択肢を含む形。3つ目が `false` の選択肢は押せない（理由は横に `why` で出す）。
pub fn segment_when<T: Copy + PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = (T, SharedString, bool)>,
    current: Option<T>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let on_pick = Rc::new(on_pick);
    ButtonGroup::new(id)
        .outline()
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (value, label, enabled))| {
                    let on_pick = on_pick.clone();
                    Button::new(index)
                        .label(label)
                        .selected(current == Some(value))
                        .disabled(!enabled)
                        .on_click(move |_, window, cx| on_pick(value, window, cx))
                }),
        )
}

/// 押すと音を戻す・原因を開く、注意の札（出力のミュート・VST のミュート）。キーでも押せる。
pub fn alert_pill(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus_visible(|style| style.border_color(color::primary()))
        .hover(|style| style.bg(color::warning().opacity(color::opacity("tint"))))
        .flex_none()
        .px_1p5()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(color::warning().opacity(color::opacity("edge")))
        .bg(color::warning().opacity(color::opacity("wash")))
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(color::warning())
        .child(text.into())
}

/// ボタンと、押せないときの理由（何をすれば押せるか）。理由はボタンの横に1行で出し、収まらなければ省いて全文をツールチップに出す（下の行を押し下げない）。
/// `id` は理由の欄の ID（同じ画面に同じ理由が2つ出ても重ならないように）。
pub fn action<R: Into<SharedString>>(
    id: impl Into<ElementId>,
    button: impl IntoElement,
    reason: Option<R>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_none().child(button))
        .when_some(reason, |this, reason| this.child(why(id, reason)))
}

/// チェックボックスと、押せないときの理由。文言は列の幅で折り返し、理由は下の1行に出す（その行はいつも取っておく）。
pub fn check_action<R: Into<SharedString>>(
    id: impl Into<ElementId>,
    checkbox: impl IntoElement,
    reason: Option<R>,
) -> Div {
    div().flex().flex_col().gap_1().child(checkbox).child(
        div()
            .h_5()
            .flex()
            .children(reason.map(|reason| why(id, reason))),
    )
}

/// 押せない理由の1行。並びの残りの幅に収め、収まらなければ省いて全文をツールチップに出す。
pub fn why(id: impl Into<ElementId>, reason: impl Into<SharedString>) -> Stateful<Div> {
    let reason: SharedString = reason.into();
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .text_sm()
        .text_color(color::muted())
        .truncate()
        .tooltip({
            let reason = reason.clone();
            move |window, cx| Tooltip::new(reason.clone()).build(window, cx)
        })
        .child(reason)
}

/// 縦に送る領域。`area` は id を持つ中身で、送り位置は `handle` が覚える。
/// 下に続きがあるときだけ、下端にうすいフェードと動かない下向きの山形を重ねる（DESIGN 10.3、#1001）。
/// フェードは押せず、下の操作の邪魔をしない。`behind` は領域の背景の色。
pub fn scroll_y(handle: &ScrollHandle, area: Stateful<Div>, behind: Hsla) -> Div {
    let more_below = |handle: &ScrollHandle| {
        auralyn_ui_model::scroll::more_below(
            handle.offset().y.as_f32(),
            handle.max_offset().y.as_f32(),
        )
    };
    let more = more_below(handle);
    div()
        .relative()
        .min_h_0()
        .child(
            area.size_full()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(handle),
        )
        // 送れる量は描くたびの配置で決まる。窓の大きさや中身が変わって印と食い違ったら、次の描画でやり直す。
        .child({
            let handle = handle.clone();
            canvas(
                move |_, window, _| {
                    if more_below(&handle) != more {
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        })
        .when(more, |this| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(40.))
                    .flex()
                    .justify_center()
                    .items_end()
                    .pb_1()
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(behind.opacity(0.), 0.),
                        linear_color_stop(behind, 1.),
                    ))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .xsmall()
                            .text_color(color::muted()),
                    ),
            )
        })
        .vertical_scrollbar(handle)
}

/// スライダーの溝に描くもの。`range` と `value` は画面の単位、`mark` は基準の目印の値。
pub struct Guide {
    pub range: (f32, f32),
    pub value: f32,
    pub mark: Option<f32>,
    pub disabled: bool,
    pub label: SharedString,
}

impl Guide {
    /// 範囲と今の値を `state` から読む。
    pub fn of(
        state: &Entity<gpui_kit::component::slider::SliderState>,
        mark: Option<f32>,
        disabled: bool,
        label: SharedString,
        cx: &App,
    ) -> Self {
        let read = state.read(cx);
        Self {
            range: (read.min_value(), read.max_value()),
            value: read.value().end(),
            mark,
            disabled,
            label,
        }
    }
}

/// 横のスライダーに、基準の目印と、起点から今の値までの塗りを足す（#988）。
/// 部品は左端から塗るので、その溝と塗りを透明にし、溝・塗り・目印を下に描く。起点は `slider::origin`（0 をまたぐ範囲は 0）。
/// 目盛りは均等（部品の Linear）とする。
pub fn slider(
    state: &Entity<gpui_kit::component::slider::SliderState>,
    guide: Guide,
) -> impl IntoElement {
    use auralyn_ui_model::slider::{fill, fraction};
    let Guide {
        range: (min, max),
        value,
        mark,
        disabled,
        label,
    } = guide;
    let (from, to) = fill(min, max, value);
    div()
        .relative()
        .w_full()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h_6()
                .flex()
                .items_center()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h_1p5()
                        .rounded_full()
                        .bg(color::track())
                        .when(disabled, |this| this.opacity(color::opacity("half")))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(from))
                                .w(relative(to - from))
                                .rounded_full()
                                .bg(color::primary()),
                        )
                        .when_some(mark, |this, mark| {
                            this.child(
                                div()
                                    .absolute()
                                    .top(px(-3.))
                                    .h(px(12.))
                                    .w(px(2.))
                                    .ml(px(-1.))
                                    .left(relative(fraction(min, max, mark)))
                                    .rounded_full()
                                    .bg(color::muted()),
                            )
                        }),
                ),
        )
        .child(
            gpui_kit::component::slider::Slider::new(state)
                .horizontal()
                .disabled(disabled)
                .bg(gpui_kit::transparent_black())
                // 外周が消えるので、塗りと見分けられる文字の色でつまみを塗る。
                .text_color(color::foreground())
                .accessibility_label(label),
        )
}

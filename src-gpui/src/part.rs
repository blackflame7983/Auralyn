//! 画面どうしで同じ形の部品：見出しつきの区画と、補足の文、ファイルの窓。画面からエンジンへの命令の送り口。
//! 量（`Level`）・ミュート（`mute`）・開閉の行（`disclosure`）は、役割ごとにここの1つだけを使う（`source_rules` の試験）。

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use auralyn_ui_model::slider::Gesture;
use auralyn_ui_model::unread::Unread;
use auralyn_ui_model::{chain, number};
use gpui_kit::assets::IconName;
use gpui_kit::base::{transition, transition_with_status, MotionStatus, Presence, Transition};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Escape;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Colorize as _};
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{follow_focus, revealed, Button, Input, Revealed};
use crate::engine::Command;
use crate::i18n::{core, core_with, keys, Lang};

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
    summary: Option<SharedString>,
    result: Option<(SharedString, bool)>,
    result_raw: Option<(Lang, String)>,
    trailing: Option<AnyElement>,
    fold: Option<Fold>,
    /// 畳ませない間の開閉。見出しがそのフォーカスの行き先を受け継ぐ（`Fold::focus_head`）。
    held: Option<Fold>,
    open_by_default: bool,
    body: AnyElement,
}

/// 区画を畳んでいるか。区画を持つ画面が覚え、見出しの行を押して切り替える。
/// 利用者が選ぶまで（`chosen` が `None`）は、画面が決めた既定（`Card::open_by_default`、無ければ畳む）に従う。
/// 開閉の動きは `Unfold` が、この状態だけから決める。見出しの行のフォーカス（`head`）もここに持ち、
/// 閉じていく中身にあったフォーカスを `Unfold` がそこへ戻す。
#[derive(Clone, Default)]
pub struct Fold {
    chosen: Rc<Cell<Option<bool>>>,
    head: Rc<OnceCell<FocusHandle>>,
}

impl Fold {
    /// 見出しの行（`fold_line`）のフォーカス。初めて描くときに作る。
    fn head(&self, cx: &App) -> FocusHandle {
        self.head
            .get_or_init(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// 見出しの行へフォーカスを移す（中の押した部品が、結果が届いて消えるとき）。
    pub fn focus_head(&self, window: &mut Window, cx: &mut App) {
        self.head(cx).focus(window, cx);
    }

    /// 既定で畳む区画が、いま開いているか。
    pub fn is_open(&self) -> bool {
        self.open_or(false)
    }

    fn open_or(&self, default: bool) -> bool {
        self.chosen.get().unwrap_or(default)
    }

    pub fn set(&self, open: bool) {
        self.chosen.set(Some(open));
    }
}

/// 自前の押せる部品のフォーカスの印。縁の内側に 2px の枠を描く（DESIGN 7）。`focus_visible` に渡す。
/// `ring` は主色。主色が地に埋もれる部品（ミュート中の緊急ミュート）だけ、別の色を渡す。
/// 枠線の太さではなく内側の影で描き、印が出ても大きさと並びを変えない。影は中を塗らないので、地が透ける部品にも使える。
/// 影は丸ごと置き換わるので、もとの影を残す部品は `keep` に渡す。
pub fn focus_ring(style: StyleRefinement, ring: Hsla, keep: Option<BoxShadow>) -> StyleRefinement {
    let inner = BoxShadow {
        color: ring,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
    };
    style
        .border_color(ring)
        .shadow(keep.into_iter().chain([inner]).collect())
}

/// 押すと開け閉めする行。行のどこを押しても（Enter・Space でも）開閉し、`content` の右に ∨/∧ を出す。
/// 読み上げは `label` と開閉の状態。見えている値は、使う側が `aria_description` に入れる（`aria_label` があると中の文は読まれない）。
/// 中に押せる部品を置くときは、`Card` の ⓘ・右の部品のように押し始めを止め、押しても開閉しないようにする。
fn fold_line(
    id: impl Into<ElementId>,
    fold: &Fold,
    open: bool,
    label: impl Into<SharedString>,
    content: impl IntoElement,
    cx: &App,
) -> Revealed<Stateful<Div>> {
    // 畳ませない間の見出し（`Card::held`）が Tab で止めない設定にするので、戻す（設定は同じハンドルで共有される）。
    let head = fold.head(cx).tab_stop(true);
    let fold = fold.clone();
    revealed(div().id(id))
        .role(Role::Button)
        .aria_label(label)
        .aria_expanded(open)
        .track_focus(&head)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_3()
        // フォーカスの枠が中の文に重ならないよう、並びを変えずに外へ 4px 広げる。
        .p_1()
        .m(rems(-0.25))
        .rounded(px(color::radius("control")))
        .focus_visible(|style| focus_ring(style, color::primary(), None))
        .on_click(move |_, window, _| {
            fold.set(!open);
            window.refresh();
        })
        .child(div().flex_1().min_w_0().child(content))
        .child(
            Icon::new(if open {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .text_color(color::muted()),
        )
}

/// カードの中と右の列の、押すと開け閉めする行（`fold_line`）。カードの見出し（`Card::fold`）は枠なし、この行は枠つきにする（#1081）。
/// 枠は右端の小さな印だけでは押せる所に見えないため。使う側では枠を足し引きしない。
pub fn disclosure(
    id: impl Into<ElementId>,
    fold: &Fold,
    open: bool,
    label: impl Into<SharedString>,
    content: impl IntoElement,
    cx: &App,
) -> Revealed<Stateful<Div>> {
    fold_line(id, fold, open, label, content, cx)
        .m_0()
        .px_3()
        .py_2()
        .border_1()
        .border_color(color::control_border())
        .hover(|style| style.bg(color::track()))
}

/// 畳む区画の中身。開くときは `motion.open`、閉じるときは `motion.close` で、中身の高さを測って切り取りながら
/// 伸び縮みさせる（DESIGN 5.6 の「高さを動かさない」の、この部品だけの例外）。
/// 閉じている途中に開き直すと、今の高さから折り返す（`transition` が残りの時間を縮める）。
/// 中身の自然な高さは、開き終えて止まっている間も描くたびに測って覚え、閉じ始めの1枚目からその高さで切り取る。
/// 動いている間だけ切り取り、開き終えたら中身をそのまま置く（中身の高さが変わってもすぐ追う）。閉じ終えたら描かない
/// （動きなしで閉じたときだけ、フォーカスを見出しへ戻すために高さ 0 で1枚描く）。
/// 見出しとの間 `gap` は中身の上に含め、閉じ終える前に間だけが残らないようにする。動きを減らす設定では、
/// `transition_with_status` がすぐ行き先を返すので、すぐ開く・閉じる。
#[derive(IntoElement)]
pub struct Unfold {
    id: ElementId,
    fold: Fold,
    open: bool,
    gap: Rems,
    body: AnyElement,
}

impl Unfold {
    pub fn new(
        id: impl Into<ElementId>,
        fold: &Fold,
        open: bool,
        gap: Rems,
        body: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            fold: fold.clone(),
            open,
            gap,
            body: body.into_any_element(),
        }
    }
}

impl RenderOnce for Unfold {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = Transition::new(color::motion(if self.open { "open" } else { "close" }))
            .ease(ease_out_quint());
        let shown = transition_with_status(
            (self.id.clone(), "unfold"),
            if self.open { 1. } else { 0. },
            policy,
            window,
            cx,
        );
        let moving = matches!(shown.status, MotionStatus::Delayed | MotionStatus::Running);
        // 閉じていく中身は描き続けるので、Tab の順からは外れない（gpui-pre は描いた部品の tab stop を外す口を持たない）。
        // 閉じる間だけ中身の入れ物にフォーカスを追わせ（Tab では止まらない）、前の1枚で中にフォーカスがあれば見出しへ戻す。
        // 止まっている間は追わせない（空いた所を押すと入れ物にフォーカスが移り、読み上げに名前の無い部品が増える）ので、
        // 閉じ始めは2枚目で戻す。動きを減らす設定ですぐ閉じたときも、高さ 0 で1枚だけ描いて追わせ、次の1枚で戻す。
        let inside = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        if !self.open && inside.contains_focused(window, cx) {
            self.fold.head(cx).focus(window, cx);
            // 描いている間の focus は描き直しを頼まないので、見出しのフォーカスの印を次の1枚で描く。
            window.request_animation_frame();
        }
        let drawn = window.use_keyed_state((self.id.clone(), "drawn"), cx, |_, _| false);
        let farewell = !self.open && !moving && *drawn.read(cx);
        // 動いて閉じたときは、動いている間に戻してある。見えない中身を Tab の順に残さないよう、閉じ終えたら描かない。
        drawn.update(cx, |drawn, _| *drawn = self.open);
        if farewell {
            window.request_animation_frame();
        } else if !self.open && !moving {
            return Empty.into_any_element();
        }
        // gpui-base の `MotionReveal` は自分の要素の状態にしか高さを持たず、止まっている間の普通の `div` では
        // 測った高さが次の描画へ残らない（閉じ始めの1枚目が高さ 0 になった）。中身の高さは自分で測る。
        let natural = window.use_keyed_state((self.id.clone(), "height"), cx, |_, _| px(0.));
        let height = *natural.read(cx);
        // 入れ物は block なので、切り取っている間も中身は自然な高さのまま並ぶ。
        div()
            .on_children_prepainted(move |bounds, _, cx| {
                if let Some(body) = bounds.first() {
                    natural.update(cx, |natural, _| *natural = body.size.height);
                }
            })
            .id(self.id)
            .when(moving || farewell, |this| {
                this.h(height * shown.value).overflow_hidden()
            })
            .when(!self.open, |this| this.track_focus(&inside))
            .child(div().pt(self.gap).child(self.body))
            .into_any_element()
    }
}

/// 浮く面（お知らせ）が出るときに、上から降りる量。
const ARRIVE_DROP: f32 = 6.;

/// 出ると消えるを対にした浮く面（お知らせ）の進み具合。`present` になると `motion.enter` で出し、外れると `motion.exit` で
/// 消す。消え終えるまで `Some`（0〜1）を返すので、使う側は直前の中身を描き続ける。出る途中で外れると今の進み具合から戻り、
/// 消える途中で戻ると出し直す。動きを減らす設定では、すぐ出る・消える。描くのは `arrive`。
pub fn arrival(
    id: impl Into<ElementId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let policy = Transition::new(color::motion(if present { "enter" } else { "exit" }))
        .ease(ease_out_quint());
    let sample = Presence::new(id.into(), present)
        .transition(policy)
        .sample(window, cx);
    sample.should_render().then_some(sample.progress)
}

/// `arrival` の進み具合で、浮く面を上から `ARRIVE_DROP` 降ろしながら出す。`top` は止まる位置。位置と不透明度だけを動かす。
pub fn arrive(surface: Div, top: Pixels, progress: f32) -> Div {
    surface
        .top(top - px(ARRIVE_DROP * (1. - progress)))
        .opacity(progress)
}

/// 画面の中で切り替わる部分（入力の種類・開いた欄）が下から上がる量。
const SHIFT_RISE: f32 = 4.;

/// ページ・子の列を開いたとき、中身を不透明度だけで短く出す（`motion.page`）。動かさないので、切り替えの速さを損なわない。
/// `id` が変わるたびに動き直す。
pub fn fade<E: IntoElement + Styled + 'static>(id: ElementId, element: E) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(color::motion("page")).with_easing(ease_out_quint()),
        |this, delta| this.opacity(delta),
    )
}

/// 録っている印の脈が描き直す回数の上限（1秒あたり）。1.6 秒のゆっくりした脈に毎フレームは要らない。
const PULSE_FPS: f32 = 30.;

/// 録っている印の脈の不透明度。`delta` は1周の中の位置（0〜1）で、始まりは 1、半周で `opacity.half` まで下がる。
/// 動きを減らす設定では、gpui-pre が繰り返す動きを始まり（0）で止めて描くので、始まりを 1 の山にずらしておく。
fn breath(delta: f32) -> f32 {
    pulsating_between(color::opacity("half"), 1.)(delta + 0.25)
}

/// 録っている間の印（REC）だけを、`motion.pulse` の周期でゆっくり脈打たせる。本番中に動くのはこれだけで、
/// 実行中の点と緊急ミュートには付けない（DESIGN 5.6）。動きを減らす設定では不透明度 1 で止まる。
pub fn pulse<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(color::motion("pulse"))
            .repeat()
            .with_easing(breath)
            .with_max_fps(PULSE_FPS),
        |this, opacity| this.opacity(opacity),
    )
}

/// 画面の中で切り替わった部分を、控えめにふわっと出す（`motion.shift`）。`id` に今の選択を含めると、選び直すたびに動く。
pub fn shift<E: IntoElement + Styled + 'static>(id: ElementId, element: E) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(color::motion("shift")).with_easing(ease_out_quint()),
        |this, delta| {
            this.opacity(delta)
                .relative()
                .top(px(SHIFT_RISE * (1. - delta)))
        },
    )
}

/// 見出しの右の要約を同じ行に残す最小の幅。これより狭いと「…」だけになるので、右の部品ごと次の行へ回す。
const SUMMARY_MIN: f32 = 48.;

impl Card {
    pub fn new(title: &'static str, body: impl IntoElement) -> Self {
        Self {
            icon: None,
            title,
            hint: None,
            summary: None,
            result: None,
            result_raw: None,
            trailing: None,
            fold: None,
            held: None,
            open_by_default: false,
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

    /// 見出しの行を押すと中身を畳めるようにする（`fold_line`）。畳んでいる間も見出し・要約・右の部品は出す。
    /// `attention`（注意・失敗が出ている）の間は畳まずに開いたままにし、開閉もさせない。
    pub fn fold(mut self, fold: &Fold, attention: bool) -> Self {
        self.fold = (!attention).then(|| fold.clone());
        self.held = attention.then(|| fold.clone());
        self
    }

    /// 利用者がまだ開閉を選んでいない間に開いておくか（問題があるときに開く区画）。選んだあとはその選択に従う。
    pub fn open_by_default(mut self, open: bool) -> Self {
        self.open_by_default = open;
        self
    }

    /// 見出しの右に出す今の状態の短い文（薄い色）。畳める区画では、行の読み上げの説明にも入れる。
    pub fn summary(mut self, summary: impl Into<SharedString>) -> Self {
        self.summary = Some(summary.into()).filter(|summary| !summary.is_empty());
        self
    }

    /// 操作の結果の文。見出しのすぐ下に折り返して全文を出し、出ている間だけ場所を取る（監査 S4）。
    /// `warning`（断った理由・失敗）は注意の色にする。
    pub fn result(mut self, text: impl Into<SharedString>, warning: bool) -> Self {
        self.result = Some((text.into(), warning));
        self
    }

    /// 結果の文の後ろの ⓘ に置く原文（`failed` と同じ扱い）。
    pub fn result_raw(mut self, lang: Lang, raw: impl Into<String>) -> Self {
        self.result_raw = Some((lang, raw.into()));
        self
    }

    /// 見出しの右の部品（スイッチなど）。畳める区画でも、押したときは開閉しない。
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let title = self.title;
        let open = self
            .fold
            .as_ref()
            .map(|fold| fold.open_or(self.open_by_default));
        // 畳める区画では見出しの行が開閉のボタンになる。中の押せる部品は、押し始めを行へ伝えない。
        let own = |element: AnyElement| match open {
            Some(_) => div()
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(element)
                .into_any_element(),
            None => element,
        };
        // 見出しと ⓘ は縮めない。要約は残りの幅で省略し、`SUMMARY_MIN` も残らないときは右の部品ごと次の行へ回す。
        // GPUI は文を折り返さない幅で測るので、左を `min_w_0` で縮めると、見出しが ⓘ ごと右の要約へはみ出して重なる。
        let right = (self.summary.is_some() || self.trailing.is_some()).then(|| {
            div()
                .flex()
                .flex_1()
                .justify_end()
                .items_center()
                .gap_2()
                .when_some(self.summary.clone(), |this, summary| {
                    this.child(
                        div()
                            .flex_1()
                            .w_0()
                            .min_w(px(SUMMARY_MIN))
                            .truncate()
                            .text_right()
                            .text_sm()
                            .text_color(color::muted())
                            .child(summary),
                    )
                })
                .children(self.trailing.map(own))
        });
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .max_w_full()
                    .items_center()
                    .gap_2()
                    .when_some(self.icon, |this, icon| {
                        this.child(Icon::new(icon).text_color(color::muted()))
                    })
                    .child(
                        div()
                            .id(SharedString::new_static(title))
                            .min_w_0()
                            .role(Role::Heading)
                            .aria_level(2)
                            .aria_label(title)
                            .font_weight(FontWeight::SEMIBOLD)
                            // 開閉させない間も、移したフォーカスを失わない。押せないので Tab では止めず、枠も付けない（次の Tab はここから進む）。
                            .when_some(self.held.as_ref(), |this, fold| {
                                this.track_focus(&fold.head(cx).tab_stop(false))
                            })
                            .child(title),
                    )
                    .when_some(self.hint, |this, (lang, text)| {
                        this.child(own(div()
                            .flex_none()
                            .child(hint(format!("{title}-hint"), lang, text))
                            .into_any_element()))
                    }),
            )
            .children(right);
        let head = match (&self.fold, open) {
            (Some(fold), Some(open)) => fold_line(
                SharedString::from(format!("{title}-fold")),
                fold,
                open,
                title,
                header,
                cx,
            )
            .when_some(
                fold_description(
                    self.summary.as_ref(),
                    self.result.as_ref().map(|(text, _)| text),
                ),
                |this, description| this.aria_description(description),
            )
            .into_any_element(),
            _ => header.into_any_element(),
        };
        let raw = self.result_raw;
        let result = self.result.map(|(text, warning)| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_sm()
                .text_color(if warning {
                    color::warning()
                } else {
                    color::muted()
                })
                .child(div().min_w_0().child(text))
                .when_some(raw, |this, (lang, raw)| {
                    this.child(div().flex_none().child(hint(
                        format!("{title}-result"),
                        lang,
                        crate::obs_text::original(lang, &raw),
                    )))
                })
        });
        panel()
            // 結果は開閉の行の外に置き（押しても畳まない）、畳んでいる間も見出しの下に出す。
            .child(div().flex().flex_col().gap_1().child(head).children(result))
            .map(|this| match (&self.fold, open) {
                // 見出しとの間は `Unfold` が中身の上に持つ（面の間 `gap_3` と同じ 0.75rem）。
                (Some(fold), Some(open)) => this.gap_0().child(Unfold::new(
                    SharedString::from(format!("{title}-body")),
                    fold,
                    open,
                    rems(0.75),
                    self.body,
                )),
                _ => this.child(self.body),
            })
    }
}

/// 開閉の行の読み上げの説明。行に `aria_label` があると中の文は読まれないので、見出しの右の状態と、
/// 行の外（見出しの下）に出す操作の結果の両方を入れ、Tab で行へ戻っても結果が聞こえるようにする。
fn fold_description(
    summary: Option<&SharedString>,
    result: Option<&SharedString>,
) -> Option<SharedString> {
    match (summary, result) {
        (Some(summary), Some(result)) => Some(format!("{summary} · {result}").into()),
        (summary, result) => summary.or(result).cloned(),
    }
}

/// カードの面：地より明るい面・薄い枠・角丸・内側 `space.inset`（DESIGN 5.1）。見出しのある区画は `Card`、
/// 見出しを持たない区画（音の流れ・声の通り道・VST の並び・接続）もこの面に載せ、枠の有無を混ぜない。
/// 中の要素の間は 12px（使う側が `gap_*` で替えてよい）。
pub fn panel() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p(color::space("inset"))
        .rounded(px(color::radius("card")))
        .border_1()
        .border_color(color::border())
        .bg(color::card())
}

/// 補足の説明。文を画面に並べず、ⓘ を押す（Enter・Space でも）と小さな窓に出す。
pub fn hint(
    id: impl Into<SharedString>,
    lang: Lang,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    named_hint(id, core(lang, keys::HELP_MORE), text)
}

/// 読み上げの名前を指定した ⓘ（同じ画面に並ぶ失敗を、名前で区別する）。
fn named_hint(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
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
                .accessibility_label(name),
        )
        .child(
            // 文字列だけでは読み上げの節にならない。
            div()
                .id(SharedString::from(format!("{id}-body")))
                .role(Role::Note)
                .aria_label(text.clone())
                .max_w(px(HINT_WIDTH))
                .text_sm()
                .child(text),
        )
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

/// ページの区画（題名・カード・列）を縦に重ねる。間は `space.section` にし、画面ごとに選ばない（DESIGN 5.5）。
pub fn stack() -> Div {
    div().flex().flex_col().gap(color::space("section"))
}

/// 2列の上に、2列と同じ幅で置く（ホームの声の通り道、ホットキーの一覧）。1列に折り返したときは、その1列の幅になる。
pub fn across(content: impl IntoElement) -> Div {
    div().w_full().max_w(two_columns()).child(content)
}

/// 2列を並べたときの幅の上限：`column-max` の2列と、列の間。
fn two_columns() -> Pixels {
    color::width("column-max") * 2. + color::space("section")
}

/// ページの外周。外周 `space.page` の内側に2列（`column` の2列と列の間）が並ぶ幅からは `space.page`、
/// それより狭いページ（1列に折り返す）では `space.page-narrow` にして、中身へ幅を譲る（DESIGN 5.5）。
/// `width` はページの領域の幅（`page` の `container_query` が測る）で、窓の幅ではない。
pub fn page_inset(width: Pixels) -> Pixels {
    let wide = color::space("page");
    if width - wide * 2. >= color::width("column") * 2. + color::space("section") {
        wide
    } else {
        color::space("page-narrow")
    }
}

/// ページの領域：縦に送り、外周を `page_inset` で決める。`overlay` は外周を受け、ページの上に重ねるもの（お知らせ）を返す。
/// 外周はページの領域の幅で選び、窓の幅は読まない（DESIGN 10.8）。
pub fn page(
    scroll: &ScrollHandle,
    label: &'static str,
    content: impl IntoElement,
    overlay: impl FnOnce(Pixels) -> AnyElement + 'static,
) -> impl IntoElement {
    let scroll = scroll.clone();
    let content = content.into_any_element();
    container_query(move |size, _, _| {
        let inset = page_inset(size.width);
        scroll_y(
            &scroll,
            div()
                .id("page")
                .role(Role::Main)
                .aria_label(label)
                .p(inset)
                .child(content),
            color::background(),
        )
        .size_full()
        .child(overlay(inset))
    })
    .min_w_0()
    .flex_1()
}

/// 広い窓では2列、狭くなると1列に折り返す（各列は `column`〜`column-max`）。左に主な情報、右に補助を置く。
/// 窓の幅は読まない（DESIGN 10.8）。
pub fn columns(left: impl IntoElement, right: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(color::space("section"))
        .child(column(left))
        .child(column(right))
}

/// 操作の隣に置く補助（音づくりの「いまの効き」）。2列では右に、1列に折り返すと操作の上に出し、どの幅でも操作の隣に置く。
/// 並びは `main`・`aside` のままにし（Tab と読み上げは操作が先）、`flex-wrap: wrap-reverse` で折り返した行を上へ積む。
/// 窓の幅は読まない（DESIGN 10.8）。
pub fn beside(main: impl IntoElement, aside: impl IntoElement) -> impl IntoElement {
    let mut row = div()
        .flex()
        .flex_wrap_reverse()
        .gap(color::space("section"))
        .child(column(main))
        .child(column(aside));
    // 折り返しを逆にすると flex-start は行の下端になる。論理の上端（Start）でそろえる。
    row.style().align_items = Some(AlignItems::Start);
    row
}

/// 2列の1列（`column`〜`column-max`）。
fn column(content: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w(color::width("column"))
        .max_w(color::width("column-max"))
        .child(content)
}

/// 処理が下げた量のゲージの太さ。音づくりの「いまの効き」と、声の通り道の段の値の下。
const GAUGE_HEIGHT: f32 = 6.;
const MINI_GAUGE_HEIGHT: f32 = 2.;

/// 処理が下げた量のゲージ（DESIGN.md 10.6）。計器の溝（`well`）に、左端の 0 dB から右端の 20 dB までを
/// 青緑（`aurora-teal`）で塗り、6・12 dB に目盛りの切れ目を入れる。量の読み（平滑化・保持）は `chain::Stage`。
/// `None`（OFF・読めていない段）は溝も描かず、同じ高さだけ取る（行の高さを変えない）。
pub fn gauge(amount_db: Option<f32>) -> Div {
    let Some(amount_db) = amount_db else {
        return div().w_full().h(px(GAUGE_HEIGHT));
    };
    gauge_bar(amount_db, px(GAUGE_HEIGHT), &chain::GAUGE_TICKS_DB)
}

/// 声の通り道の段の値の下に置く細いゲージ。目盛りは引かない。
pub fn mini_gauge(amount_db: f32) -> Div {
    gauge_bar(amount_db, px(MINI_GAUGE_HEIGHT), &[])
}

/// 目盛りは、溝の上では薄い線、塗りの上では切れ目に見せる（どちらも 3:1 以上、#1079）。溝の線を塗りの下に敷き、
/// 切れ目を塗りの中に入れて塗りの幅で切るので、塗りの端が目盛りに重なる間も消えない。
fn gauge_bar(amount_db: f32, height: Pixels, ticks: &[f32]) -> Div {
    let filled = chain::gauge_position(amount_db);
    let tick = |at: f32, color: Hsla| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(at))
            .w(px(1.))
            .bg(color)
    };
    let places = ticks.iter().map(|db| chain::gauge_position(*db));
    div()
        .relative()
        .w_full()
        .h(height)
        .rounded_full()
        .overflow_hidden()
        .bg(color::well())
        .children(places.clone().map(|at| tick(at, color::muted())))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(relative(filled))
                .overflow_hidden()
                .bg(color::aurora_teal())
                .children(
                    places
                        .filter(|at| *at < filled)
                        .map(|at| tick(at / filled, color::card())),
                ),
        )
}

/// 補足の文（小さく、薄い色）。
pub fn note(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(color::muted())
        .child(text.into())
}

/// 選ぶ前に要る1文（操作の前提・効く範囲）。見た目は [`note`] と同じで、読み上げでも読めるように節にする
/// （文字列だけでは読み上げの節にならない）。
pub fn told(id: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Note)
        .aria_label(text.clone())
        .min_w_0()
        .text_sm()
        .text_color(color::muted())
        .child(text)
}

/// 失敗の1行。本文は表示言語の決まった文にし、`raw`（エンジンや OS の原文。訳さない）は ⓘ の奥に置く（#833）。
/// 原文を本文へつなげると、英語の表示でも日本語が出る。読み上げにも本文だけを載せる。
pub fn failed(
    id: impl Into<SharedString>,
    lang: Lang,
    text: impl Into<SharedString>,
    raw: Option<&str>,
) -> Div {
    let id = id.into();
    let text = text.into();
    let more = format!("{}: {text}", core(lang, keys::HELP_MORE));
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_sm()
        .child(
            div()
                .id(SharedString::from(format!("{id}-text")))
                .role(Role::Status)
                .aria_label(text.clone())
                .min_w_0()
                .text_color(color::warning())
                .child(text),
        )
        .when_some(raw.filter(|raw| !raw.is_empty()), |this, raw| {
            this.child(div().flex_none().child(named_hint(
                id,
                more,
                crate::obs_text::original(lang, raw),
            )))
        })
}

/// 状態をまだ一度も読めていないカードの中身。読み込み中と、読めなかった（原文と読み直しのボタン）を分ける。
pub fn unread(id: &'static str, lang: Lang, error: Option<String>, retry: Button) -> Div {
    let body = div().flex().flex_col().items_start().gap_2();
    match Unread::of(error) {
        Unread::Loading => body.child(loading(id, lang)),
        Unread::Failed(raw) => body
            .child(failed(id, lang, core(lang, keys::FAILED_READ), Some(&raw)))
            .child(retry),
    }
}

/// まだ一度も読めていない状態を待っている間の1行。読み上げにも載せる。
pub fn loading(id: &'static str, lang: Lang) -> impl IntoElement {
    let text = core(lang, keys::STATE_LOADING);
    div()
        .id((id, 0usize))
        .role(Role::Status)
        .aria_label(text)
        .child(note(text))
}

/// ボタンと、その横の1行（押せない理由、または押すと起きること）。狭い窓では下へ折り返す。
pub fn noted(button: Button, text: Option<String>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(button)
        .children(text.map(|text| {
            div()
                .flex_1()
                .min_w(color::width("flex-min"))
                .child(note(text))
        }))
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

/// フォルダーを1つ聞いてから `then` を呼ぶ。やめたときは何もしない。
/// 選べなかったときは、画面で伝えられるように `Err` を渡す。
pub fn open_folder(cx: &mut App, then: impl FnOnce(anyhow::Result<PathBuf>, &mut App) + 'static) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |cx| {
        // 外側の `Err` は、答える前にアプリの窓が閉じたとき。
        let Ok(answer) = chosen.await else { return };
        let folder = answer
            .map(|paths| paths.and_then(|paths| paths.into_iter().next()))
            .transpose();
        if let Some(folder) = folder {
            cx.update(|cx| then(folder, cx));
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
    let group = RadioGroup::vertical(id)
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
        });
    revealed(group)
}

/// どれか1つを選ぶ（短い語の選択肢）。つながった切り替えにして、押すと動くボタンと見分ける。
pub fn segment<T: Copy + PartialEq + 'static>(
    id: impl Into<SharedString>,
    lang: Lang,
    options: &[(T, &'static str)],
    current: Option<T>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Segment {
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
) -> Segment {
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
/// 押した処理は子のボタンに付ける（`ButtonGroup` の `on_click` は Enter・Space では呼ばれない）。
pub fn segment_when<T: Copy + PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = (T, SharedString, bool)>,
    current: Option<T>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Segment {
    let on_pick = Rc::new(on_pick);
    let mut selected = None;
    let buttons = options
        .into_iter()
        .enumerate()
        .map(|(index, (value, label, enabled))| {
            let chosen = current == Some(value);
            if chosen {
                selected = Some(index);
            }
            let on_pick = on_pick.clone();
            Button::new(index)
                .label(label)
                .outline()
                .h(px(SEGMENT_HEIGHT))
                .selected(chosen)
                .toggled(chosen)
                .disabled(!enabled)
                .on_click(move |_, window, cx| on_pick(value, window, cx))
        })
        .collect();
    Segment {
        id: id.into(),
        buttons,
        selected,
        held: false,
    }
}

/// つながった切り替えの高さ（部品の Medium のボタンと同じ）。お知らせを設定のタブの下に出す位置にも使う。
pub const SEGMENT_HEIGHT: f32 = 32.;

/// 選んだ印の下端の線の太さと、下の縁からの間（px）。
const SEGMENT_BAR: f32 = 2.;
const SEGMENT_BAR_INSET: f32 = 3.;

/// つながった切り替えの溝・選んだ印の地・選んだ印の線の色。溝と地は部品の枠線のボタンの地
/// （gpui-component 0.11.0 の outline の Normal・Active）と同じ色で、差は 1.5:1 ほどしかない。
/// 選んだかは主色の線で見分け、線は溝と地のどちらとも 3:1 以上にする（WCAG 1.4.11、#1006、
/// 試験 `color::tests::the_segment_mark_stands_off_in_every_theme`）。
pub(crate) fn segment_colors(theme: &gpui_kit::component::Theme) -> [Hsla; 3] {
    [
        theme.input_background(),
        theme.input.mix_oklab(theme.transparent, 0.7),
        theme.primary,
    ]
}

/// つながった切り替えの列。選んだ印は、選んだボタンの位置へ `motion.slide` で滑らせる。
/// 印の位置はボタンを描いたあとに測り（左端のボタンからの相対）、次の描画で置く。測る前（初めの1枚）は、
/// ボタン自身の選んだ地で描く。動きを減らす設定では、印はすぐ移る。
#[derive(IntoElement)]
pub struct Segment {
    id: SharedString,
    buttons: Vec<Button>,
    selected: Option<usize>,
    held: bool,
}

impl Segment {
    /// その処理が OFF で、選んでもまだ音に効かない間。選んだ印の線を主色にしない（#784）。
    pub fn held(mut self, held: bool) -> Self {
        self.held = held;
        self
    }
}

impl RenderOnce for Segment {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let measured = window.use_keyed_state(
            SharedString::from(format!("{}-bounds", self.id)),
            cx,
            |_, _| Vec::<Bounds<Pixels>>::new(),
        );
        let count = self.buttons.len();
        let last = count.saturating_sub(1);
        let spots = measured.read(cx).clone();
        let ready = count > 0 && spots.len() == count;
        let mark = self.selected.filter(|_| ready).map(|index| {
            let policy = Transition::new(color::motion("slide")).ease(ease_out_quint());
            let spot = transition(
                (self.id.clone(), "segment-mark"),
                spots[index],
                policy,
                window,
                cx,
            );
            (index, spot)
        });
        let theme = cx.theme();
        let radius = theme.radius;
        let [track, chosen, bar] = segment_colors(theme);
        let bar = if self.held { color::muted() } else { bar };
        div()
            .on_children_prepainted(move |bounds, window, cx| {
                // 下の層の後ろにあるボタンだけを、左端のボタンからの相対で覚える。変わったら描き直して印を合わせる。
                let buttons = &bounds[bounds.len().saturating_sub(count)..];
                let origin = buttons.first().map(|b| b.origin).unwrap_or_default();
                let spots: Vec<_> = buttons
                    .iter()
                    .map(|b| Bounds::new(b.origin - origin, b.size))
                    .collect();
                if *measured.read(cx) != spots {
                    measured.update(cx, |measured, _| *measured = spots);
                    window.request_animation_frame();
                }
            })
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .when(ready, |this| {
                let (first, end) = (spots[0], spots[last]);
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(first.origin.x)
                        .w(end.right() - first.origin.x)
                        .rounded(radius)
                        .bg(track),
                )
            })
            .when_some(mark, |this, (index, spot)| {
                // 角は行き先のボタンの形（端だけ丸める）にそろえる。地の差は小さいので、下端に主色の線を引いて見分ける。
                let mark = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(spot.origin.x)
                    .w(spot.size.width)
                    .bg(chosen)
                    .child(
                        div()
                            .absolute()
                            .left(radius)
                            .right(radius)
                            .bottom(px(SEGMENT_BAR_INSET))
                            .h(px(SEGMENT_BAR))
                            .rounded_full()
                            .bg(bar),
                    );
                this.child(match index {
                    _ if count == 1 => mark.rounded(radius),
                    0 => mark.rounded_l(radius),
                    _ if index == last => mark.rounded_r(radius),
                    _ => mark,
                })
            })
            .children(self.buttons.into_iter().enumerate().map(|(index, button)| {
                // 1本の枠につなげる：内側の角を丸めず、隣と重なる左の線を消す。
                let button = match index {
                    _ if count == 1 => button,
                    0 => button.rounded_r_none(),
                    _ if index == last => button.rounded_l_none().border_l_0(),
                    _ => button.rounded_none().border_l_0(),
                };
                // 測れたら、地と選んだ印は下の層が描く。
                button.when(ready, |this| this.bg(transparent_black()))
            }))
    }
}

/// 押すと音を戻す・原因を開く、注意の札（出力のミュート・VST のミュート）。キーでも押せる。
pub fn alert_pill(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
) -> Revealed<Stateful<Div>> {
    revealed(div().id(id))
        .role(Role::Button)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus_visible(|style| focus_ring(style, color::primary(), None))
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
/// キーで隠れた部品へ移ったら、見える所まで送る（`control::follow_focus`、#1093）。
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
        .child(follow_focus(
            handle,
            area.size_full()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(handle),
        ))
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
                    .h(px(auralyn_ui_model::scroll::FADE))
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

thread_local! {
    /// 動かしている途中のつまみと、それを最後の描画で使える状態で描いたか。画面のスレッドだけが触る。
    static GESTURE: RefCell<Gesture<WeakEntity<SliderState>>> = const { RefCell::new(Gesture::new()) };
}

/// 描画の始め（`MainView::render`）に呼ぶ。前の描画で、動かしている途中のつまみを描かなかったら
/// （区画を畳む・画面を移る・表示が替わる・使えなくなる）、今の値で離したことにする（`finish`）。
pub fn begin_pass(window: &mut Window, cx: &mut App) {
    crate::control::begin_pass();
    finish(GESTURE.with_borrow_mut(Gesture::begin_pass), window, cx);
}

/// 描画の合間（`MainView::tick`）に呼ぶ。描き直しが来なくても、描かれなくなったつまみを待たせない。
pub fn finish_unseen(window: &mut Window, cx: &mut App) {
    finish(GESTURE.with_borrow_mut(Gesture::lost), window, cx);
}

/// 窓をトレイへ隠すとき（隠れている間は描かない）と、配信 VST の保存のように今の値をまとめて扱う操作の前に呼ぶ。
/// 描いていても離したことにする。`Release` は今の処理のあとで購読へ届くので、確定より後に送るものは `defer` する。
pub fn finish_moving(window: &mut Window, cx: &mut App) {
    finish(GESTURE.with_borrow_mut(Gesture::take), window, cx);
}

/// 描かれなくなったつまみを今の値で離したことにし（`Release` を出すので、使う側が確定する）、ポインタのドラッグも終える。
/// 描かれていないスライダーには離したことが届かず、試しの値がエンジンに残って、あとの別の確定に混ざって保存されるため。
/// `handle_release` は押されている印が立っているときだけ出して印を下ろすので、あとでマウスを離しても2回目は出ない。
/// ドラッグを終えないと、押したまま戻ったときに同じドラッグの `on_drag_move` でまた動き出し、離して2回目の確定が走る。
/// つまみが消えていれば（VST の行を消したなど）持ち主を下ろすだけで、ドラッグには触れない（そのあと始めた別のドラッグかもしれない）。
fn finish(lost: Option<WeakEntity<SliderState>>, window: &mut Window, cx: &mut App) {
    let Some(state) = lost.and_then(|slider| slider.upgrade()) else {
        return;
    };
    state.update(cx, |state, cx| state.handle_release(cx));
    cx.stop_active_drag(window);
}

/// 量を変える1つ（音量・強さ・天井など）。スライダーの状態と、既定の値（溝の目印、ダブルクリックと ↶ で戻す値）を持つ。
/// 送り方（動かしている間に送るか、離したときだけか、下書きか）は、使う側が `state` を購読して決める。
/// 動かしている間（`held`）は、エンジンや保存から読んだ値でつまみを動かさない（`sync`）。
#[derive(Clone)]
pub struct Level {
    state: Entity<SliderState>,
    default: f32,
    /// 値のボタンのフォーカス。数の欄を出している間（ボタンを描かない間）も残し、Enter・Esc で閉じたら戻す。
    focus: FocusHandle,
}

impl Level {
    /// `(min, max, step)` の範囲（画面の単位）で、既定の値から始める。
    pub fn new(cx: &mut App, (min, max, step): (f32, f32, f32), default: f32) -> Self {
        let state = cx.new(|_| {
            SliderState::new()
                .min(min)
                .max(max)
                .step(step)
                .default_value(default)
        });
        // キー・数の入力・ダブルクリックは Change のすぐあとに Release が来るので、動かしている途中にならず、
        // ほかのつまみを動かしている途中に来ても持ち主を替えない（`Gesture::changed`）。
        cx.subscribe(&state, |state, event: &SliderEvent, _| {
            GESTURE.with_borrow_mut(|gesture| match event {
                SliderEvent::Change(_) => gesture.changed(state.downgrade()),
                SliderEvent::Release(_) => gesture.released(&state),
            })
        })
        .detach();
        Self {
            state,
            default,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// 購読する相手。`Change` は動かしている間、`Release` は離したとき（キー・数の入力・ダブルクリックは続けて両方）。
    pub fn state(&self) -> &Entity<SliderState> {
        &self.state
    }

    /// 今の値（画面の単位）。動かしている間もついてくる。
    pub fn value(&self, cx: &App) -> f32 {
        self.state.read(cx).value().end()
    }

    /// 動かしている間か：このつまみが動かしている途中（`Change` のあと `Release` がまだ来ない）で、ポインタのドラッグが続いている。
    /// 押しただけで動かしていない間はドラッグではない。描かれなくなったら `begin_pass` などが離したことにする。
    pub fn held(&self, cx: &App) -> bool {
        cx.has_active_drag() && GESTURE.with_borrow(|gesture| gesture.owns(&self.state))
    }

    /// エンジンや保存から読んだ値にする。動かしている間は動かさない（離したときの値が送られる）。
    pub fn sync(&self, value: f32, window: &mut Window, cx: &mut App) {
        if !self.held(cx) {
            self.set(value, window, cx);
        }
    }

    /// 利用者が選んだ値にする（ショートカットなど）。動かしている間でも入れる。
    pub fn set(&self, value: f32, window: &mut Window, cx: &mut App) {
        self.state
            .update(cx, |state, cx| state.set_value(value, window, cx));
    }

    /// 既定の値へ戻す。離したときと同じく Change と Release を出すので、送り方は使う側の購読がそのまま決める。
    pub fn reset(&self, window: &mut Window, cx: &mut App) {
        let default = self.default;
        self.state.update(cx, |state, cx| {
            state.set_value(default, window, cx);
            cx.emit(SliderEvent::Change(state.value()));
            cx.emit(SliderEvent::Release(state.value()));
        });
    }

    /// 値のボタンへフォーカスを移す（隣の押せる部品が、押す前に消えるとき）。
    pub fn focus_value(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// 1行の形。`named` は読み上げの名前、`show` は値の書き方（`percent`・`whole`・`tenth`）。
    pub fn row(
        &self,
        lang: Lang,
        named: impl Into<SharedString>,
        show: fn(f32) -> String,
    ) -> LevelRow {
        LevelRow {
            level: self.clone(),
            lang,
            named: named.into(),
            show,
            label: None,
            disabled: false,
            held: false,
            trailing: None,
            stacked: false,
        }
    }
}

/// `Level` の1行：名前・スライダー・値の欄。値はスライダーのもので、動かしている間もついてくる。
/// 値を押すと数を入れる欄になり（`value_edit`）、スライダーのダブルクリックで既定へ戻す（#988）。
#[derive(IntoElement)]
pub struct LevelRow {
    level: Level,
    lang: Lang,
    named: SharedString,
    show: fn(f32) -> String,
    label: Option<SharedString>,
    disabled: bool,
    held: bool,
    trailing: Option<AnyElement>,
    stacked: bool,
}

impl LevelRow {
    /// 行に出す名前（訳した文言）。VST の枠のように名前がほかにあるときは付けない。
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// その処理が OFF で、値がまだ音に効かない間。塗りを主色にしない（動かせるかは変えない。#784）。
    pub fn held(mut self, held: bool) -> Self {
        self.held = held;
        self
    }

    /// 行の右端に置く部品（`mute` など）。
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    /// 右の列の音量（既定 100%）の形。上の行に名前・↶（既定でないとき）・値、下の行にスライダーを幅いっぱいに置く。
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }
}

/// 1行の形で、溝に残す最小の幅と、値の欄の幅。
const MIN_TRACK: f32 = 120.;
const VALUE_WIDTH: f32 = 64.;
/// 溝と値を並べるのに要る幅（間は `gap_3` の 12px）。これより狭い所に置くと右へはみ出す。
#[cfg(test)]
pub(crate) const LEVEL_ROW_MIN: f32 = MIN_TRACK + 12. + VALUE_WIDTH;

impl RenderOnce for LevelRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            level,
            lang,
            named,
            show,
            label,
            disabled,
            held,
            trailing,
            stacked,
        } = self;
        let value = level.value(cx);
        let slider = div()
            .on_mouse_up(MouseButton::Left, {
                let level = level.clone();
                move |event, window, cx| {
                    if event.click_count == 2 && !disabled {
                        level.reset(window, cx);
                    }
                }
            })
            .child(slider(&level, disabled, held, named.clone(), cx));
        let value_box = value_box(&level, lang, named.clone(), show(value), disabled, cx);
        if stacked {
            return div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        // ↶（xsmall = 20px）と数の欄が出ても消えても行の高さを変えない。
                        .h_5()
                        .text_xs()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(color::muted())
                                .children(label),
                        )
                        .when(value != level.default && !disabled, |this| {
                            this.child(
                                Button::new(ElementId::NamedInteger(
                                    "slider-reset".into(),
                                    level.state.entity_id().as_u64(),
                                ))
                                .icon(IconName::Undo2)
                                .ghost()
                                .xsmall()
                                .tooltip(core(lang, keys::RESET_TO_100))
                                .accessibility_label(core_with(
                                    lang,
                                    keys::RESET_NAMED,
                                    &[("name", &named)],
                                ))
                                .on_click(move |_, window, cx| level.reset(window, cx)),
                            )
                        })
                        .child(
                            value_box
                                .w(px(48.))
                                .h_5()
                                .justify_end()
                                .font_weight(FontWeight::MEDIUM),
                        ),
                )
                .child(slider)
                .into_any_element();
        }
        // 名前の右に溝の最小幅が残らない幅では、名前を上の行へ回す（溝が細ると細かく動かせない。#1074）。
        // それでも入らない幅（2列になったばかりの VST の行）では、右端の部品を下の行の右へ回す。
        // 溝・値・右端の部品は `flex_auto`（元の幅が中身の幅）にし、名前を先に、右端の部品をあとに回す。
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .when_some(label, |this, label| {
                this.child(div().flex_none().max_w_full().text_sm().child(label))
            })
            .child(
                div()
                    .flex_auto()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_3()
                    .gap_y_1()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().flex_1().min_w(px(MIN_TRACK)).child(slider))
                            .child(value_box.w(px(VALUE_WIDTH)).h(px(24.)).text_sm()),
                    )
                    .children(trailing.map(|trailing| div().flex_none().ml_auto().child(trailing))),
            )
            .into_any_element()
    }
}

/// 値の欄。押すと数を入れる欄になる。欄と値で幅と高さを同じにし（使う側が決める）、行をずらさない。
fn value_box(
    level: &Level,
    lang: Lang,
    named: SharedString,
    shown: String,
    disabled: bool,
    cx: &App,
) -> Div {
    div().flex_none().flex().items_center().child(
        match crate::value_edit::editing(&level.state, cx).filter(|_| !disabled) {
            // Input は Esc を受けても閉じない（伝えるだけ）ので、外側で受けて閉じる。
            Some(input) => div()
                .w_full()
                .on_action(|_: &Escape, window, cx| crate::value_edit::close(window, cx))
                .child(Input::new(&input).xsmall().aria_label(named))
                .into_any_element(),
            None => {
                let state = level.state.clone();
                let back = level.focus.clone();
                revealed(div().id(ElementId::NamedInteger(
                    "slider-value".into(),
                    level.state.entity_id().as_u64(),
                )))
                .px_1()
                .rounded_sm()
                .when(!disabled, |this| {
                    let open = shown.clone();
                    this.role(Role::Button)
                        .aria_label(core_with(lang, keys::TYPE_VALUE, &[("name", &named)]))
                        .track_focus(&level.focus)
                        .cursor_pointer()
                        .hover(|style| style.bg(color::muted().opacity(color::opacity("tint"))))
                        .focus_visible(|style| focus_ring(style, color::primary(), None))
                        .on_click(move |_, window, cx| {
                            crate::value_edit::open(&state, &back, open.clone(), window, cx)
                        })
                })
                .child(shown)
                .into_any_element()
            }
        },
    )
}

/// 値の書き方：百分率。
pub fn percent(value: f32) -> String {
    format!("{}%", number::fixed(value, 0))
}

/// 値の書き方：整数（単位は名前に書いてある）。
pub fn whole(value: f32) -> String {
    number::fixed(value, 0)
}

/// 値の書き方：小数1桁。
pub fn tenth(value: f32) -> String {
    number::fixed(value, 1)
}

/// ミュートで何の音を消すか。読み上げの名前になる。
#[derive(Clone, Copy)]
pub enum Muting<'a> {
    /// VST の枠（その名前）。
    Vst(&'a str),
    /// 配信ミックスの声。
    Voice,
    /// 配信ミックスのオケ。
    Music,
}

/// ミュートの切り替え（VST の枠、配信ミックスの声とオケ）。文字は「ミュート」、読み上げの名前は `what` で決まる。
/// 音を消している間は危険の色で塗り、通常のトグルと見分ける（DESIGN 5.2）。押したときの処理は使う側が付ける。
/// 右の列の緊急ミュートと押せる注意の札は 5.8 の例外で、これを使わない。
pub fn mute(id: impl Into<ElementId>, lang: Lang, muted: bool, what: Muting) -> Button {
    let named: SharedString = match what {
        Muting::Vst(name) => core_with(lang, keys::VST_MUTE_NAMED, &[("arg0", &name)]).into(),
        Muting::Voice => core(lang, keys::MIX_VOICE_MUTE).into(),
        Muting::Music => core(lang, keys::MIX_MUSIC_MUTE).into(),
    };
    Button::new(id)
        .label(core(lang, keys::VST_MUTE))
        .map(|this| if muted { this.danger() } else { this.outline() })
        .small()
        .toggled(muted)
        .accessibility_label(named)
}

/// 横のスライダーに、既定の値の目印と、起点から今の値までの塗りを足す（#988）。範囲と今の値は状態から読む。
/// 部品は左端から塗るので、その溝と塗りを透明にし、溝・塗り・目印を下に描く。起点は `slider::origin`（0 をまたぐ範囲は 0）。
/// 目盛りは均等（部品の Linear）とする。
fn slider(
    level: &Level,
    disabled: bool,
    held: bool,
    label: SharedString,
    cx: &App,
) -> impl IntoElement {
    use auralyn_ui_model::slider::{fill, fraction};
    // 使える状態で描いたつまみだけが、離したことを受ける（使えないと Slider はマウスを離したことを聞かない）。
    if !disabled {
        GESTURE.with_borrow_mut(|gesture| gesture.drawn(&level.state));
    }
    let state = level.state.read(cx);
    let (min, max, value) = (state.min_value(), state.max_value(), state.value().end());
    let mark = level.default;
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
                                .bg(if held {
                                    color::muted()
                                } else {
                                    color::primary()
                                }),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(-3.))
                                .h(px(12.))
                                .w(px(2.))
                                .ml(px(-1.))
                                .left(relative(fraction(min, max, mark)))
                                .rounded_full()
                                .bg(color::muted()),
                        ),
                ),
        )
        .child(revealed(
            Slider::new(&level.state)
                .horizontal()
                .disabled(disabled)
                .bg(gpui_kit::transparent_black())
                // 外周が消えるので、塗りと見分けられる文字の色でつまみを塗る。
                .text_color(color::foreground())
                .accessibility_label(label),
        ))
}

#[cfg(test)]
mod tests {
    use crate::color;
    use gpui_kit::{px, SharedString};

    #[test]
    fn the_fold_row_reads_the_result_shown_below_the_heading() {
        // 結果は開閉の行の外に描くので、行の説明に入れないと Tab で行へ戻ったときに聞こえない。
        let summary = SharedString::from("2件");
        let result = SharedString::from("割り当てました");
        assert_eq!(
            super::fold_description(None, Some(&result)).as_deref(),
            Some("割り当てました")
        );
        assert_eq!(
            super::fold_description(Some(&summary), Some(&result)).as_deref(),
            Some("2件 · 割り当てました")
        );
        assert_eq!(
            super::fold_description(Some(&summary), None).as_deref(),
            Some("2件")
        );
        assert_eq!(super::fold_description(None, None), None);
    }

    #[test]
    fn the_rec_pulse_rests_fully_visible_and_dips_to_half() {
        // 動きを減らす設定では、繰り返す動きは始まり（0）で止まる。止まった REC を薄く見せない。
        assert!((super::breath(0.) - 1.).abs() < 1e-4);
        assert!((super::breath(1.) - 1.).abs() < 1e-4);
        let low = (0..=100)
            .map(|step| super::breath(step as f32 / 100.))
            .fold(f32::MAX, f32::min);
        assert!((low - color::opacity("half")).abs() < 1e-4, "{low}");
        assert!((super::breath(0.5) - low).abs() < 1e-4);
    }

    #[test]
    fn the_page_inset_is_wide_only_where_two_columns_fit_inside_it() {
        // 外周 24px は2列（320 + 16 + 320 = 656px）が外周 24px の内側に並ぶページ（704px 以上）だけ。
        // 1列に折り返すページは 16px にして中身へ幅を譲る（DESIGN 5.5）。期待は px で書き、トークンや式が
        // 変わったら落ちるようにする（688px は 16px の外周なら2列が入る幅で、ここではまだ狭い）。
        for (width, inset) in [
            (320., 16.),
            (687., 16.),
            (688., 16.),
            (703., 16.),
            (704., 24.),
            (705., 24.),
            (1920., 24.),
        ] {
            assert_eq!(super::page_inset(px(width)), px(inset), "{width}px");
        }
    }
}

//! 押せる部品（ボタン・切り替え・選ぶ欄・入力欄）と、キーでフォーカスを移したときに隠れた部品までページを送る仕組み（#1093）。
//! gpui-pre 0.3.14 は、フォーカスが移っても送れる領域を動かさず、`FocusHandle` から部品の位置を取る口も持たない。
//! そこで部品を `Revealed` で包み、フォーカスが移った1枚だけ、包みごとに位置とフォーカスの入れ物を控える。
//! 描き終えたら、いまのフォーカスを含むいちばん小さい包みを探し、隠れていれば送る。
//! 画面では gpui-kit の部品を直に使わず、同じ名前のここの型を使う（試験 `controls_come_from_the_control_module`）。

use std::cell::{Cell, RefCell};

use gpui_kit::component::button::{ButtonVariant, ButtonVariants};
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::component::select::{SelectDelegate, SelectState};
use gpui_kit::component::text::Text;
use gpui_kit::component::{self as kit, Disableable, Selectable, Sizable, Size};
use gpui_kit::*;

/// フォーカスを受ける部品の包み。並びに自分の箱を足さないので、中の部品をそのまま置いたのと同じに並ぶ。
pub struct Revealed<E>(E);

pub type Button = Revealed<kit::button::Button>;
pub type Switch = Revealed<kit::switch::Switch>;
pub type Checkbox = Revealed<kit::checkbox::Checkbox>;
pub type Input = Revealed<kit::input::Input>;
pub type Select<D> = Revealed<kit::select::Select<D>>;

/// 自前の押せる部品を包む。
pub fn revealed<E: IntoElement>(element: E) -> Revealed<E> {
    Revealed(element)
}

/// 部品が持つ組み立ての関数を、包んだまま呼べるようにする。
macro_rules! pass {
    ($(fn $name:ident($($arg:ident: $kind:ty),*);)*) => {
        $(pub fn $name(self, $($arg: $kind),*) -> Self {
            Self(self.0.$name($($arg),*))
        })*
    };
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self(kit::button::Button::new(id))
    }

    pub fn icon(self, icon: impl Into<kit::Icon>) -> Self {
        Self(self.0.icon(icon.into()))
    }

    pass! {
        fn label(label: impl Into<SharedString>);
        fn accessibility_label(label: impl Into<SharedString>);
        fn tooltip(tooltip: impl Into<SharedString>);
        fn on_click(handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static);
        fn outline();
        fn loading(loading: bool);
        fn track_focus(handle: &FocusHandle);
        fn toggled(toggled: bool);
        fn dropdown_caret(caret: bool);
    }
}

impl Switch {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self(kit::switch::Switch::new(id))
    }

    pass! {
        fn checked(checked: bool);
        fn label(label: impl Into<Text>);
        fn accessibility_label(label: impl Into<SharedString>);
        fn on_click(handler: impl Fn(&bool, &mut Window, &mut App) + 'static);
    }
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self(kit::checkbox::Checkbox::new(id))
    }

    pass! {
        fn checked(checked: bool);
        fn label(label: impl Into<Text>);
        fn on_click(handler: impl Fn(&bool, &mut Window, &mut App) + 'static);
    }
}

impl Input {
    pub fn new(state: &Entity<kit::input::InputState>) -> Self {
        Self(kit::input::Input::new(state))
    }

    pass! {
        fn aria_label(label: impl Into<SharedString>);
        fn disabled(disabled: bool);
    }
}

impl<D: SelectDelegate + 'static> Select<D> {
    pub fn new(state: &Entity<SelectState<D>>) -> Self {
        Self(kit::select::Select::new(state))
    }

    pass! {
        fn placeholder(text: impl Into<SharedString>);
        fn search_placeholder(text: impl Into<SharedString>);
        fn accessibility_label(label: impl Into<SharedString>);
        fn menu_width(width: impl Into<Length>);
        fn disabled(disabled: bool);
    }
}

impl<E: Styled> Styled for Revealed<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.0.style()
    }
}

impl<E: ParentElement> ParentElement for Revealed<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements)
    }
}

impl<E: InteractiveElement> InteractiveElement for Revealed<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}

impl<E: StatefulInteractiveElement> StatefulInteractiveElement for Revealed<E> {}

impl<E: Disableable> Disableable for Revealed<E> {
    fn disabled(self, disabled: bool) -> Self {
        Self(self.0.disabled(disabled))
    }
}

impl<E: Sizable> Sizable for Revealed<E> {
    fn with_size(self, size: impl Into<Size>) -> Self {
        Self(self.0.with_size(size))
    }
}

impl<E: Selectable> Selectable for Revealed<E> {
    fn selected(self, selected: bool) -> Self {
        Self(self.0.selected(selected))
    }

    fn is_selected(&self) -> bool {
        self.0.is_selected()
    }

    // 既定の実装は `selected` と同じ扱いにする。ボタンは「開いている」を別に持つので、そのまま渡す。
    fn open(self, open: bool) -> Self {
        Self(self.0.open(open))
    }

    fn is_open(&self) -> bool {
        self.0.is_open()
    }
}

impl ButtonVariants for Button {
    fn with_variant(self, variant: ButtonVariant) -> Self {
        Self(self.0.with_variant(variant))
    }
}

impl DropdownMenu for Button {}

impl<E: IntoElement> IntoElement for Revealed<E> {
    type Element = Spot;

    fn into_element(self) -> Spot {
        Spot(self.0.into_any_element())
    }
}

/// 1枚の間に控えた、包みのフォーカスの入れ物と位置。
type Spots = Vec<(FocusHandle, Bounds<Pixels>)>;

thread_local! {
    /// 送れる領域がフォーカスの行き先を探している間だけ `Some`。画面のスレッドだけが触る。
    static SPOTS: RefCell<Option<Spots>> = const { RefCell::new(None) };
    /// ページの上に重ねた面（お知らせ）の位置。描くたびに置き直す。
    static COVER: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// `Revealed` の中身。並びの箱は中の部品のものをそのまま返す。
pub struct Spot(AnyElement);

impl Element for Spot {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        SPOTS.with_borrow_mut(|spots| {
            if let Some(spots) = spots {
                // 入れ物のフォーカスは位置を引くためだけに置く。`track_focus` と違い、押してもフォーカスは移らず、
                // Tab でも止まらず、読み上げの節も増えない。
                let inside = cx.focus_handle();
                window.set_focus_handle(&inside, cx);
                spots.push((inside, bounds));
            }
        });
        self.0.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

/// 送れる領域の中身を包み、キーで移ったフォーカスが隠れていれば見える所まで送る。マウスで移ったときは送らない。
/// 前の1枚のフォーカスは領域の id ごとに覚える。同じ画面に領域が2つあるので（ページと右の列）、固定の id にしない。
pub fn follow_focus(handle: &ScrollHandle, area: Stateful<Div>) -> impl IntoElement {
    Follow {
        id: Element::id(&area),
        handle: handle.clone(),
        area: area.into_any_element(),
    }
}

struct Follow {
    id: Option<ElementId>,
    handle: ScrollHandle,
    area: AnyElement,
}

impl Element for Follow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.area.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let focused = window.focused(cx);
        // 前の1枚からフォーカスが移ったか。初めの1枚は、移ったことにしない。
        let moved = id.is_some_and(|id| {
            window.with_element_state(id, |last: Option<Option<FocusHandle>>, _| {
                let moved = last.is_some_and(|last| last != focused);
                (moved, focused.clone())
            })
        });
        let seeking = moved && focused.is_some() && window.last_input_was_keyboard();
        if !seeking {
            self.area.prepaint(window, cx);
            return;
        }
        SPOTS.set(Some(Vec::new()));
        self.area.prepaint(window, cx);
        let spots = SPOTS.take().unwrap_or_default();
        // 位置を控えたときの送り位置。描き終えるまでにホイールで動いても、同じ時点の値で計算する。
        let offset = self.handle.offset();
        let handle = self.handle.clone();
        // どの包みがフォーカスを含むかは、この1枚を描き終えると引ける。
        window.on_next_frame(move |window, cx| {
            let target = spots
                .iter()
                .filter(|(inside, _)| inside.contains_focused(window, cx))
                .min_by_key(|(_, bounds)| bounds.size.height);
            if let Some((_, target)) = target {
                show(&handle, offset, *target, window);
            }
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.area.paint(window, cx);
    }
}

/// `target`（送り位置が `offset` のときの、窓の中の位置）が隠れていれば、見える所まで送る。
fn show(handle: &ScrollHandle, offset: Point<Pixels>, target: Bounds<Pixels>, window: &mut Window) {
    let view = handle.bounds();
    let covered = COVER
        .get()
        .filter(|cover| cover.intersects(&view))
        // お知らせより上に全体が見えている部品は、動かさない。
        .filter(|cover| target.top() < view.top() || target.bottom() > cover.top())
        .map_or(view.top(), |cover| cover.bottom().max(view.top()));
    let to = auralyn_ui_model::scroll::reveal(
        offset.y.as_f32(),
        handle.max_offset().y.as_f32(),
        (covered.as_f32(), view.bottom().as_f32()),
        (target.top().as_f32(), target.bottom().as_f32()),
    );
    if let Some(y) = to {
        handle.set_offset(point(offset.x, px(y)));
        window.refresh();
    }
}

/// 描画の始めに、前の1枚の重ねた面を忘れる。
pub fn begin_pass() {
    COVER.set(None);
}

/// ページの上に重ねる面（お知らせ）の中に置き、親の位置を控える（描かない）。
pub fn cover() -> impl IntoElement {
    canvas(|bounds, _, _| COVER.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .size_full()
}

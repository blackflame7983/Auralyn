//! スライダーの値を押して数を入れる欄（#988）。同時に開くのは1つだけなので、アプリ全体で1つ持つ。
//! Enter で入れた数にして送り、保存する（離したときと同じ Change→Release）。Esc で取り消し、フォーカスが外れても閉じる。

use auralyn_ui_model::typed::typed;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;

struct Open {
    slider: EntityId,
    input: Entity<InputState>,
    /// 開く前のフォーカス（値のボタン）。閉じたら戻す。
    back: Option<FocusHandle>,
    _events: Subscription,
}

#[derive(Default)]
struct ValueEdit(Option<Open>);

impl Global for ValueEdit {}

/// `slider` の値を入れている欄（開いていなければ `None`）。
pub fn editing(slider: &Entity<SliderState>, cx: &App) -> Option<Entity<InputState>> {
    cx.try_global::<ValueEdit>()
        .and_then(|edit| edit.0.as_ref())
        .filter(|open| open.slider == slider.entity_id())
        .map(|open| open.input.clone())
}

/// 欄を開く。`shown` は今の値の表示（選んだ状態で入れておく）。
pub fn open(slider: &Entity<SliderState>, shown: String, window: &mut Window, cx: &mut App) {
    let back = window.focused(cx);
    let input = cx.new(|cx| InputState::new(window, cx).default_value(shown));
    input.update(cx, |input, cx| {
        input.focus(window, cx);
        input.select_all(window, cx);
    });
    let target = slider.clone();
    let events =
        window.subscribe(
            &input,
            cx,
            move |input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let text = input.read(cx).value();
                    target.update(cx, |state, cx| {
                        let (min, max, step) =
                            (state.min_value(), state.max_value(), state.step_value());
                        if let Some(value) = typed(&text, min, max, step) {
                            state.set_value(value, window, cx);
                            cx.emit(SliderEvent::Change(state.value()));
                            cx.emit(SliderEvent::Release(state.value()));
                        }
                    });
                    close(window, cx);
                }
                InputEvent::Blur => close(window, cx),
                _ => {}
            },
        );
    cx.set_global(ValueEdit(Some(Open {
        slider: slider.entity_id(),
        input,
        back,
        _events: events,
    })));
    window.refresh();
}

/// 欄を閉じ、開く前のフォーカスへ戻す（Esc・Enter のあと）。
pub fn close(window: &mut Window, cx: &mut App) {
    // 受け手の中で自分の購読を落とさないよう、次に回す。
    window.defer(cx, |window, cx| {
        let open = cx
            .try_global::<ValueEdit>()
            .and_then(|edit| edit.0.as_ref())
            .and_then(|open| open.back.clone());
        cx.set_global(ValueEdit::default());
        if let Some(back) = open {
            window.focus(&back, cx);
        }
        window.refresh();
    });
}

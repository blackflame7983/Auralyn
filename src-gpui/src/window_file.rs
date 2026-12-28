//! 窓の位置・大きさ・最大化の保存（`gpui_window.json`）。使い道によらず1つ。戻し方の規則は `auralyn_ui_model::window_place`。

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use auralyn_ui_model::window_place::{self, Place, Rect};
use gpui_kit::*;

const FILE: &str = "gpui_window.json";
const VERSION: u64 = 1;
/// 枠の上下の厚み（題名の帯と下の縁。Windows の既定は拡大率 100% で 39px）の半分。戻した窓の帯が画面の外へ出ないように空ける。
const FRAME: f32 = 19.;

/// 保存した置き方。無い・読めない・値がおかしいときは `None`（既定の大きさで中央に開く）。
pub fn load(config_dir: &Path) -> Option<Place> {
    parse(&std::fs::read_to_string(config_dir.join(FILE)).ok()?)
}

fn save(config_dir: &Path, place: &Place) -> std::io::Result<()> {
    crate::store::write_atomic(&config_dir.join(FILE), to_text(place).as_bytes())
}

fn to_text(place: &Place) -> String {
    let Rect {
        x,
        y,
        width,
        height,
    } = place.rect;
    serde_json::json!({
        "version": VERSION,
        "display": place.display,
        "x": x, "y": y, "width": width, "height": height,
        "maximized": place.maximized,
    })
    .to_string()
}

fn parse(text: &str) -> Option<Place> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("version")?.as_u64()? != VERSION {
        return None;
    }
    let number = |key: &str| {
        let number = value.get(key)?.as_f64()? as f32;
        number.is_finite().then_some(number)
    };
    let rect = Rect {
        x: number("x")?,
        y: number("y")?,
        width: number("width")?,
        height: number("height")?,
    };
    (rect.width > 0. && rect.height > 0.).then_some(Place {
        display: value.get("display")?.as_str()?.to_owned(),
        rect,
        maximized: value.get("maximized")?.as_bool()?,
    })
}

/// 開く窓の枠と画面。覚えた画面が無ければ、主の画面の中央へ大きさだけを引き継ぐ。
pub fn open_at(
    saved: Option<&Place>,
    min: Size<Pixels>,
    cx: &App,
) -> Option<(WindowBounds, DisplayId)> {
    let saved = saved?;
    let min = (min.width.as_f32(), min.height.as_f32());
    let same = cx
        .displays()
        .into_iter()
        .find(|display| id(display.as_ref()).as_ref() == Some(&saved.display));
    let missing = same.is_none();
    let display = same.or_else(|| cx.primary_display())?;
    let origin = display.bounds().origin;
    // GPUI は枠を `WINDOWPLACEMENT` の座標で読み書きする。その座標は、画面の左上ではなく作業領域（タスクバーを除いた所）の
    // 左上から測るので、上や左にタスクバーがあっても、使える所の左上を 0 とする。
    let usable = display.visible_bounds().size;
    let area = Rect {
        x: 0.,
        y: 0.,
        width: usable.width.as_f32(),
        height: usable.height.as_f32(),
    };
    let rect = if missing {
        window_place::centered(saved.rect, area, min, FRAME)
    } else {
        window_place::fit(saved.rect, area, min, FRAME)
    };
    let bounds = Bounds::new(
        origin + point(px(rect.x), px(rect.y)),
        size(px(rect.width), px(rect.height)),
    );
    let bounds = if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    Some((bounds, display.id()))
}

fn id(display: &dyn PlatformDisplay) -> Option<String> {
    display.uuid().ok().map(|uuid| uuid.to_string())
}

fn from_origin(bounds: Bounds<Pixels>, origin: Point<Pixels>) -> Rect {
    Rect {
        x: (bounds.origin.x - origin.x).as_f32(),
        y: (bounds.origin.y - origin.y).as_f32(),
        width: bounds.size.width.as_f32(),
        height: bounds.size.height.as_f32(),
    }
}

/// 窓が動いた・大きさが変わったときに控える、最後の置き方。書くのは終了の直前に1回だけ。
#[derive(Clone, Default)]
pub struct Tracker(Rc<RefCell<Option<Place>>>);

impl Tracker {
    /// 今の置き方を控える。最小化のあいだは、最大化していたかが分からなくなるので控えない。
    pub fn note(&self, window: &Window, cx: &App) {
        if crate::desktop::is_minimized(window) {
            return;
        }
        let Some(display) = window.display(cx) else {
            return;
        };
        let Some(display_id) = id(display.as_ref()) else {
            return;
        };
        let bounds = window.window_bounds();
        *self.0.borrow_mut() = Some(Place {
            display: display_id,
            rect: from_origin(bounds.get_bounds(), display.bounds().origin),
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
        });
    }

    /// 控えがあれば書く。書けなくても終了は止めない。
    pub fn save(&self, config_dir: &Path) {
        if let Some(place) = self.0.borrow().as_ref() {
            if let Err(error) = save(config_dir, place) {
                log::warn!("窓の位置を保存できません: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性まで持ち込むので、使う物だけを入れる。
    use super::{parse, to_text, Place, Rect};

    #[test]
    fn reads_what_it_writes() {
        for maximized in [true, false] {
            let place = Place {
                display: "a-b".into(),
                rect: Rect {
                    x: -12.5,
                    y: 32.,
                    width: 1024.,
                    height: 768.,
                },
                maximized,
            };
            assert_eq!(parse(&to_text(&place)), Some(place));
        }
    }

    #[test]
    fn broken_files_open_at_the_default_place() {
        for text in [
            "{",
            r#"{"version":2,"display":"a","x":0,"y":0,"width":1000,"height":700,"maximized":false}"#,
            r#"{"version":1,"display":"a","x":0,"y":0,"width":0,"height":700,"maximized":false}"#,
            r#"{"version":1,"display":"a","x":1e300,"y":0,"width":1000,"height":700,"maximized":false}"#,
            r#"{"version":1,"display":"a","x":0,"y":0,"width":1000,"height":700}"#,
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}

//! 窓の位置と大きさを、次の起動でどこへ戻すか。長さはどれも論理ピクセル。

/// 枠の左上と大きさ。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 覚える窓の置き方。
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// 置いていた画面の ID。
    pub display: String,
    /// 画面の左上から測った、最大化していないときの中身の枠。画面の並べ替えで位置が変わらないよう、画面ごとに測る。
    pub rect: Rect,
    pub maximized: bool,
}

/// 覚えた枠を、画面の使える所（`area`。タスクバーを除く。左上は画面の左上から測る）に収める。
/// `frame` は枠の上下の厚み（題名の帯を含む）の半分。GPUI は中身の枠を、外側の枠から上下に同じだけ縮めたものとして測るので、
/// 上と下に同じだけ残す。`min` は窓の最小の幅と高さ。
pub fn fit(saved: Rect, area: Rect, min: (f32, f32), frame: f32) -> Rect {
    let room = area.height - 2. * frame;
    let width = saved.width.min(area.width).max(min.0);
    let height = saved.height.min(room).max(min.1);
    let (left, top) = (area.x, area.y + frame);
    // 画面が最小の窓より小さいときは、左上をそろえて題名の帯を見せる。
    let x = saved.x.min(area.x + area.width - width).max(left);
    let y = saved.y.min(area.y + area.height - frame - height).max(top);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// 覚えた画面が無いときの置き方：大きさだけを引き継ぎ、中央に置く。
pub fn centered(saved: Rect, area: Rect, min: (f32, f32), frame: f32) -> Rect {
    let size = fit(saved, area, min, frame);
    fit(
        Rect {
            x: area.x + (area.width - size.width) / 2.,
            y: area.y + (area.height - size.height) / 2.,
            ..size
        },
        area,
        min,
        frame,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: (f32, f32) = (900., 600.);
    const FRAME: f32 = 20.;
    const AREA: Rect = rect(0., 0., 1920., 1040.);

    const fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_window_inside_the_screen_returns_to_the_same_place() {
        let saved = rect(300., 120., 1200., 800.);
        assert_eq!(fit(saved, AREA, MIN, FRAME), saved);
    }

    #[test]
    fn a_window_outside_the_screen_comes_back_with_its_title_bar_visible() {
        for saved in [
            rect(-5000., -5000., 1200., 800.),
            rect(5000., 5000., 1200., 800.),
            rect(1800., 0., 1200., 800.),
        ] {
            let got = fit(saved, AREA, MIN, FRAME);
            assert_eq!((got.width, got.height), (1200., 800.));
            assert!(got.x >= 0. && got.x + got.width <= AREA.width, "{got:?}");
            assert!(
                got.y >= FRAME && got.y + got.height <= AREA.height,
                "{got:?}"
            );
        }
    }

    #[test]
    fn a_window_larger_than_the_screen_shrinks_to_it() {
        let got = fit(rect(0., 20., 3000., 2000.), AREA, MIN, FRAME);
        assert_eq!(got, rect(0., 20., 1920., 1000.));
    }

    #[test]
    fn a_screen_smaller_than_the_minimum_still_shows_the_title_bar() {
        let area = rect(0., 40., 800., 500.);
        let got = fit(rect(100., 100., 1200., 800.), area, MIN, FRAME);
        assert_eq!(got, rect(0., 60., 900., 600.));
    }

    #[test]
    fn a_missing_screen_keeps_the_size_and_centers_the_window() {
        let got = centered(rect(4000., 900., 1200., 800.), AREA, MIN, FRAME);
        assert_eq!(got, rect(360., 120., 1200., 800.));
    }
}

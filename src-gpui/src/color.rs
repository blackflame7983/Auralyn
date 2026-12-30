//! 色は `crates/auralyn-core/tokens.json`（`auralyn-core` が埋め込んで読む）の、選んでいるテーマから取る。値をここで書かない。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use auralyn_core::design::{tokens, Theme};
use gpui_kit::component::ThemeColor;
use gpui_kit::{linear_color_stop, linear_gradient, px, rgb, App, Background, Hsla, Pixels};

/// 選んでいるテーマ（`Theme::ALL` の位置）。描くたびに読むので、変えたら窓を描き直す。
static THEME: AtomicUsize = AtomicUsize::new(1);

pub fn theme() -> Theme {
    Theme::ALL[THEME.load(Ordering::Relaxed)]
}

fn store(theme: Theme) {
    let index = Theme::ALL.iter().position(|t| *t == theme).unwrap_or(1);
    THEME.store(index, Ordering::Relaxed);
}

/// テーマを替える。部品（gpui-kit）の明暗・色・角丸も合わせ、窓を描き直す（`Theme::update` が描き直す）。ゲーミングは暗い地。
pub fn set_theme(theme: Theme, cx: &mut App) {
    store(theme);
    gpui_kit::component::Theme::change(mode(theme), None, cx);
    gpui_kit::component::Theme::update(cx, |kit| {
        paint_parts(&mut kit.colors, theme);
        kit.radius = px(radius("control"));
        kit.radius_lg = px(radius("lg"));
    });
}

/// 部品（gpui-kit）の明暗。ゲーミングは暗い地。
fn mode(theme: Theme) -> gpui_kit::component::ThemeMode {
    match theme {
        Theme::Light => gpui_kit::component::ThemeMode::Light,
        Theme::Dark | Theme::Gaming => gpui_kit::component::ThemeMode::Dark,
    }
}

/// 部品（gpui-kit）の色も同じトークンから塗る。既定の灰色・青のままだと、選んだ印やスイッチにブランドの色が出ない。
/// テーマを引数で受け、選んでいるテーマ（`THEME`）を読まずに塗る（試験はテーマごとに部品の色を作る）。
fn paint_parts(kit: &mut ThemeColor, theme: Theme) {
    let token = |name: &str| token_in(name, theme);
    let primary = token("primary");
    let tint = primary.opacity(opacity("tint"));
    let destructive = token("destructive");
    kit.background = token("background");
    kit.foreground = token("foreground");
    kit.border = token("border");
    kit.window_border = token("border");
    // 部品は input を、入力欄・枠線のボタンの縁と、欄の地（30%）に使う。面の枠は薄いので、操作の縁の色を渡す。
    kit.input = token("control-border");
    kit.ring = token("ring");
    kit.caret = primary;
    kit.selection = primary.opacity(opacity("selection"));
    kit.popover = token("popover");
    kit.popover_foreground = token("popover-foreground");
    kit.group_box = token("card");
    kit.group_box_foreground = token("foreground");
    kit.muted = token("muted");
    kit.muted_foreground = token("muted-foreground");
    kit.accent = token("accent");
    kit.accent_foreground = token("accent-foreground");
    kit.secondary = token("secondary");
    kit.secondary_foreground = token("secondary-foreground");
    kit.secondary_hover = token("accent");
    kit.button_active = token("accent");
    kit.secondary_active = tint;
    kit.list_active = tint;
    kit.link = primary;
    kit.link_hover = shade(primary, token("background"), "hover", theme);
    kit.link_active = shade(primary, token("background"), "press", theme);
    kit.slider_bar = primary;
    kit.progress_bar = primary;
    // 明るい地では、つまみをカードの白、OFF の溝を濃い灰色にする（黒いつまみは ON に見える、#984）。
    // 暗い地では、地と同じ色のつまみが OFF の溝に沈むので、文字の色にする。
    (kit.switch, kit.switch_thumb) = match theme {
        Theme::Light => (token("input"), token("card")),
        Theme::Dark | Theme::Gaming => {
            (token("input").opacity(opacity("half")), token("foreground"))
        }
    };
    // 塗りのボタン。載せる・押すで地へ薄めると、明るい地では字が読めなくなるので、字から離れる側へ寄せる（#1097）。
    for (fill, text, hover, active, color, on) in [
        (
            &mut kit.button_primary,
            &mut kit.button_primary_foreground,
            &mut kit.button_primary_hover,
            &mut kit.button_primary_active,
            primary,
            token("primary-foreground"),
        ),
        (
            &mut kit.button_danger,
            &mut kit.button_danger_foreground,
            &mut kit.button_danger_hover,
            &mut kit.button_danger_active,
            destructive,
            token("destructive-foreground"),
        ),
    ] {
        *fill = color;
        *text = on;
        *hover = shade(color, on, "hover", theme);
        *active = shade(color, on, "press", theme);
    }
    // 枠線のボタンとアイコンは、この色を字に使い、地へは部品が薄めて塗る（ふだん 0.1、載せる 0.2、押す 0.4 倍）。
    // 危険は、塗り専用の `destructive` だと暗い地で読めないので、文字用の色を渡す。
    for (fill, text, hover, active, color, on) in [
        (
            &mut kit.primary,
            &mut kit.primary_foreground,
            &mut kit.primary_hover,
            &mut kit.primary_active,
            primary,
            token("primary-foreground"),
        ),
        (
            &mut kit.danger,
            &mut kit.danger_foreground,
            &mut kit.danger_hover,
            &mut kit.danger_active,
            token("destructive-text"),
            token("background"),
        ),
        (
            &mut kit.warning,
            &mut kit.warning_foreground,
            &mut kit.warning_hover,
            &mut kit.warning_active,
            token("warning"),
            token("warning-foreground"),
        ),
        (
            &mut kit.success,
            &mut kit.success_foreground,
            &mut kit.success_hover,
            &mut kit.success_active,
            token("success"),
            token("success-foreground"),
        ),
        (
            &mut kit.info,
            &mut kit.info_foreground,
            &mut kit.info_hover,
            &mut kit.info_active,
            token("info"),
            token("info-foreground"),
        ),
    ] {
        *fill = color;
        *text = on;
        *hover = color.opacity(opacity("hover"));
        // 部品は押す間を2倍濃く塗る。字が読めるよう、半分にして載せたときと同じ濃さにそろえる。
        *active = color.opacity(opacity("hover") / 2.);
    }
}

/// `color` を、隣り合う色 `beside`（塗りなら字、リンクなら地）から離れる側へ `step` の段だけ寄せた、透けない色。
fn shade(color: Hsla, beside: Hsla, step: &str, theme: Theme) -> Hsla {
    let [text, ground] = ["foreground", "background"].map(|name| token_in(name, theme));
    let away = if (text.l - beside.l).abs() > (ground.l - beside.l).abs() {
        text
    } else {
        ground
    };
    away.blend(color.opacity(opacity(step)))
}

fn token(name: &str) -> Hsla {
    token_in(name, theme())
}

fn token_in(name: &str, theme: Theme) -> Hsla {
    let color = tokens()
        .color(name, theme)
        .unwrap_or_else(|| panic!("crates/auralyn-core/tokens.json に色 {name} がありません"));
    rgb(u32::from_be_bytes([0, color.r, color.g, color.b])).into()
}

/// 面の段（DESIGN.md 5.1）：計器の溝 `well` ＜ 地 `background` ＜ カード `card` ＜ 浮く面 `popover`。
pub fn well() -> Hsla {
    token("well")
}
pub fn background() -> Hsla {
    token("background")
}
pub fn card() -> Hsla {
    token("card")
}
/// お知らせの浮く面：`popover` に注意の色を `tint` だけ重ねる。ライトでは `popover` とカードが同じ白なので、
/// 面の色でも下のカードと地から見分ける（試験 `the_notice_stands_off_the_page_in_every_theme`）。
pub fn notice() -> Hsla {
    notice_in(theme())
}
fn notice_in(theme: Theme) -> Hsla {
    token_in("popover", theme).blend(token_in("warning", theme).opacity(opacity("tint")))
}
pub fn foreground() -> Hsla {
    token("foreground")
}
pub fn muted() -> Hsla {
    token("muted-foreground")
}
/// 面の薄い枠。輪郭は面の明るさの差で出す。
pub fn border() -> Hsla {
    token("border")
}
/// 押せる部品（入力欄・枠線のボタン・押せる行）の縁。面の枠より濃い。
pub fn control_border() -> Hsla {
    token("control-border")
}
pub fn track() -> Hsla {
    token("muted")
}
pub fn destructive_text() -> Hsla {
    token("destructive-text")
}
/// 帯の「停止」の枠。gpui-component の危険の枠（不透明度 40%）は、地との差が 3:1 に届かない。
pub fn stop_border() -> Hsla {
    stop_border_in(theme())
}
fn stop_border_in(theme: Theme) -> Hsla {
    token_in("destructive-text", theme).opacity(0.6)
}
/// 緊急ミュート中の塗り。`destructive` は塗り専用（DESIGN.md 5.1）。
pub fn destructive_soft() -> Hsla {
    destructive_soft_in(theme())
}
fn destructive_soft_in(theme: Theme) -> Hsla {
    token_in("destructive", theme).alpha(0.35)
}
/// ミュート中の緊急ミュートの字とフォーカスの枠。赤い塗りを地の色で抜く（DESIGN.md 5.1）。
pub fn emergency_ink() -> Hsla {
    emergency_ink_in(theme())
}
fn emergency_ink_in(theme: Theme) -> Hsla {
    token_in("background", theme)
}
pub fn warning() -> Hsla {
    token("warning")
}
pub fn meter_warning() -> Hsla {
    token("meter-warning")
}
pub fn meter_danger() -> Hsla {
    token("meter-danger")
}
pub fn success() -> Hsla {
    token("success")
}
pub fn aurora_green() -> Hsla {
    token("aurora-green")
}
pub fn aurora_teal() -> Hsla {
    token("aurora-teal")
}
/// オーロラの上端の淡い赤紫。音の表示の先端にだけ使う（BRANDING.md）。
pub fn aurora_rose() -> Hsla {
    token("aurora-rose")
}
pub fn primary() -> Hsla {
    token("primary")
}
/// 音の表示の塗り（DESIGN.md 10.7）。緑から青緑へ横に。メーターの正常域（`opacity` 1）と、音の流れの帯の加工後（0.95）に使う。
pub fn aurora_fill(opacity: f32) -> Background {
    linear_gradient(
        90.,
        linear_color_stop(aurora_green().opacity(opacity), 0.),
        linear_color_stop(aurora_teal().opacity(opacity), 1.),
    )
}

/// 角丸（px）。値は `crates/auralyn-core/tokens.json` の `radius` から取る。
pub fn radius(name: &str) -> f32 {
    tokens()
        .radius(name)
        .unwrap_or_else(|| panic!("crates/auralyn-core/tokens.json に角丸 {name} がありません"))
}

/// 余白（px）。値は `tokens.json` の `space` から取る。
pub fn space(name: &str) -> Pixels {
    px(tokens()
        .space(name)
        .unwrap_or_else(|| panic!("tokens.json に余白 {name} がありません")))
}

/// 不透明度の段。値は `tokens.json` の `opacity` から取る。
pub fn opacity(name: &str) -> f32 {
    tokens()
        .opacity(name)
        .unwrap_or_else(|| panic!("tokens.json に不透明度 {name} がありません"))
}

/// 幅（px）。値は `tokens.json` の `width` から取る。
pub fn width(name: &str) -> Pixels {
    px(tokens()
        .width(name)
        .unwrap_or_else(|| panic!("tokens.json に幅 {name} がありません")))
}

/// 動きの時間。値は `tokens.json` の `motion`（ms）から取る（DESIGN 5.6）。
pub fn motion(name: &str) -> Duration {
    Duration::from_secs_f32(
        tokens()
            .motion(name)
            .unwrap_or_else(|| panic!("tokens.json に動きの時間 {name} がありません"))
            / 1000.,
    )
}

#[cfg(test)]
mod tests {
    use auralyn_core::design::Theme;
    use gpui_kit::{Hsla, Rgba};

    /// WCAG のコントラスト比。
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let luminance = |color: Hsla| {
            let Rgba { r, g, b, .. } = color.into();
            let lin = |v: f32| {
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        };
        let [a, b] = [luminance(a), luminance(b)];
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn the_notice_stands_off_the_page_in_every_theme() {
        // お知らせはカードと地の上に浮くので、どちらとも面の段（1.1:1）以上離し、文字と注意の印は読める比に保つ。
        for theme in Theme::ALL {
            let notice = super::notice_in(theme);
            for (name, least) in [
                ("card", 1.1),
                ("background", 1.1),
                ("foreground", 4.5),
                ("muted-foreground", 4.5),
                ("warning", 3.0),
            ] {
                let ratio = contrast(notice, super::token_in(name, theme));
                assert!(ratio >= least, "{theme:?} {name}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn the_segment_mark_stands_off_in_every_theme() {
        // つながった切り替えはカードに載る。選んだ印の線は、溝と印の地のどちらとも 3:1 以上離す（WCAG 1.4.11、#1006）。
        for theme in Theme::ALL {
            let mut colors = gpui_kit::component::ThemeColor::default();
            super::paint_parts(&mut colors, theme);
            let mut kit = gpui_kit::component::Theme::from(&colors);
            kit.mode = super::mode(theme);
            let [track, chosen, bar] = crate::part::segment_colors(&kit);
            let track = super::token_in("card", theme).blend(track);
            let chosen = track.blend(chosen);
            // OFF の項目では、線を `muted-foreground` にする（`Segment::held`）。
            let held = super::token_in("muted-foreground", theme);
            for (name, under) in [("track", track), ("chosen", chosen)] {
                for bar in [bar, held] {
                    let ratio = contrast(bar, under);
                    assert!(ratio >= 3.0, "{theme:?} {name}: {ratio:.2}");
                }
            }
        }
    }

    #[test]
    fn button_text_reads_in_every_state_and_theme() {
        // 字は、ふだん・載せる・押すのどれでも 4.5:1 以上にする（WCAG 1.4.3、#1097・#1073・#1072）。
        for theme in Theme::ALL {
            let mut kit = gpui_kit::component::ThemeColor::default();
            super::paint_parts(&mut kit, theme);
            let check = |name: &str, text: Hsla, under: Hsla| {
                assert_eq!([text.a, under.a], [1.0; 2], "{theme:?} {name}: 透けている");
                let ratio = contrast(text, under);
                assert!(ratio >= 4.5, "{theme:?} {name}: {ratio:.2}");
            };
            for fill in [
                kit.button_primary,
                kit.button_primary_hover,
                kit.button_primary_active,
            ] {
                check("primary", kit.button_primary_foreground, fill);
            }
            for fill in [
                kit.button_danger,
                kit.button_danger_hover,
                kit.button_danger_active,
            ] {
                check("danger", kit.button_danger_foreground, fill);
            }
            for surface in ["card", "background", "popover"] {
                let surface = super::token_in(surface, theme);
                // 枠線のボタンの地の濃さは、gpui-component 0.11.0 の `outline_background` と同じ。
                for (name, text, washes) in [
                    (
                        "outline danger",
                        kit.danger,
                        [kit.danger, kit.danger_hover, kit.danger_active],
                    ),
                    (
                        "outline warning",
                        kit.warning,
                        [kit.warning, kit.warning_hover, kit.warning_active],
                    ),
                ] {
                    for (wash, strength) in washes.into_iter().zip([0.1, 0.2, 0.4]) {
                        check(name, text, surface.blend(wash.opacity(strength)));
                    }
                }
                for link in [kit.link, kit.link_hover, kit.link_active] {
                    check("link", link, surface);
                }
                check("note", super::token_in("muted-foreground", theme), surface);
            }
        }
    }

    #[test]
    fn the_stop_border_stands_off_the_band() {
        for theme in Theme::ALL {
            let band = super::token_in("background", theme);
            let ratio = contrast(band.blend(super::stop_border_in(theme)), band);
            assert!(ratio >= 3.0, "{theme:?}: {ratio:.2}");
        }
    }

    #[test]
    fn the_switch_thumb_stands_off_its_track() {
        for theme in Theme::ALL {
            let mut kit = gpui_kit::component::ThemeColor::default();
            super::paint_parts(&mut kit, theme);
            for surface in ["card", "background"] {
                let surface = super::token_in(surface, theme);
                let off = surface.blend(kit.switch);
                let ratio = contrast(kit.switch_thumb, off);
                assert!(ratio >= 3.0, "{theme:?} off: {ratio:.2}");
                if theme == Theme::Light {
                    // 白いつまみは溝の濃さだけで見えるので、溝も面から 3:1 以上離す（#984）。
                    for (name, a, b) in [
                        ("track", off, surface),
                        ("on", kit.switch_thumb, kit.primary),
                    ] {
                        let ratio = contrast(a, b);
                        assert!(ratio >= 3.0, "{theme:?} {name}: {ratio:.2}");
                    }
                }
            }
        }
    }

    #[test]
    fn gauge_ticks_and_held_fills_stand_off_in_every_theme() {
        for theme in Theme::ALL {
            let token = |name: &str| super::token_in(name, theme);
            for (name, a, b) in [
                ("tick on the well", "muted-foreground", "well"),
                ("tick on the fill", "card", "aurora-teal"),
                ("held slider", "muted-foreground", "muted"),
            ] {
                let ratio = contrast(token(a), token(b));
                assert!(ratio >= 3.0, "{theme:?} {name}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn the_focus_ring_stands_off_in_every_theme() {
        // 自前の押せる部品の枠（`part::focus_ring`）は、載る地と 3:1 以上離す（WCAG 1.4.11、#1071）。
        for theme in Theme::ALL {
            let token = |name: &str| super::token_in(name, theme);
            let [card, background] = [token("card"), token("background")];
            let wash = |under: gpui_kit::Hsla| {
                under.blend(token("warning").opacity(super::opacity("wash")))
            };
            for (name, under) in [
                ("card", card),
                ("background", background),
                ("alert on card", wash(card)),
                ("alert on background", wash(background)),
            ] {
                let ratio = contrast(token("primary"), under);
                assert!(ratio >= 3.0, "{theme:?} {name}: {ratio:.2}");
            }
            // ミュート中の緊急ミュートは、外側の赤い影が中まで塗り、その上に `destructive_soft` が載る。
            let glow = token("destructive-text");
            let muted = glow.blend(super::destructive_soft_in(theme));
            for (name, under) in [("muted fill", muted), ("muted glow", glow)] {
                let ratio = contrast(super::emergency_ink_in(theme), under);
                assert!(ratio >= 3.0, "{theme:?} {name}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn the_muted_button_text_reads_in_every_theme() {
        // ミュート中の緊急ミュートの字（`safety::render_mute`、WCAG 1.4.3、#1094）。
        // 外側の赤い影が中まで塗り、その上に `destructive_soft` が載った実際の地で比べる。
        for theme in Theme::ALL {
            let glow = super::token_in("destructive-text", theme);
            let fill = glow.blend(super::destructive_soft_in(theme));
            let ratio = contrast(super::emergency_ink_in(theme), fill);
            assert!(ratio >= 4.5, "{theme:?}: {ratio:.2}");
        }
    }

    #[test]
    fn every_color_is_in_the_tokens_of_every_theme() {
        for theme in auralyn_core::design::Theme::ALL {
            super::store(theme);
            assert_eq!(super::theme(), theme);
            every_color_is_in_the_tokens();
        }
        super::store(auralyn_core::design::Theme::Dark);
    }

    fn every_color_is_in_the_tokens() {
        for color in [
            super::well,
            super::background,
            super::card,
            super::notice,
            super::foreground,
            super::muted,
            super::border,
            super::control_border,
            super::track,
            super::destructive_text,
            super::destructive_soft,
            super::warning,
            super::meter_warning,
            super::meter_danger,
            super::success,
            super::aurora_green,
            super::aurora_teal,
            super::aurora_rose,
            super::primary,
        ] {
            assert!(color().a > 0.0);
        }
        assert!(super::radius("card") > 0.0);
        super::paint_parts(
            &mut gpui_kit::component::ThemeColor::default(),
            super::theme(),
        );
        assert!(super::radius("control") > 0.0 && super::radius("lg") > 0.0);
        for name in [
            "content",
            "column",
            "column-max",
            "flex-min",
            "field",
            "clock",
        ] {
            assert!(super::width(name) > gpui_kit::px(0.));
        }
        for name in ["page", "page-narrow", "section", "inset", "item"] {
            assert!(super::space(name) > gpui_kit::px(0.));
        }
        for name in [
            "wash",
            "tint",
            "selection",
            "edge",
            "half",
            "press",
            "hover",
        ] {
            assert!(super::opacity(name) > 0.0);
        }
        for name in [
            "page", "shift", "open", "close", "enter", "exit", "slide", "pulse",
        ] {
            assert!(!super::motion(name).is_zero());
        }
    }
}

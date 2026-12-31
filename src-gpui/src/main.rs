//! Auralyn の GPUI 版。今は右の列（本番中の操作）と、ホームの音の流れの帯を持つ。決定と知見は docs/gpui/。
//!
//! 使い方：`auralyn-gpui [--lang ja|en] [--config-dir <フォルダ>]`
//! 言語を指定しなければ、保存した表示言語で開く。
//! 既定の設定のフォルダは `%APPDATA%\com.kuro7983.auralynhost`。保存した最後の音声の設定で開始する。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod autostart_file;
mod color;
mod connect;
mod connect_assist;
mod connect_map;
mod control;
mod desktop;
mod engine;
mod favorite_file;
mod frame_stats;
mod home;
mod hotkeys;
mod i18n;
mod known_good_file;
mod launch;
mod limiter;
mod live;
mod locale_file;
mod measure;
mod mic_check;
mod mix;
mod modes;
mod obs;
mod obs_changes;
mod obs_link;
mod obs_text;
mod obs_timing;
mod part;
mod post_mix;
mod prep;
mod prep_file;
mod preset_file;
mod presets;
mod recent_file;
mod recovery;
mod scan_file;
mod scene_file;
mod scenes;
mod settings;
mod setup;
mod shell;
mod sound;
#[cfg(test)]
mod source_rules;
mod store;
mod theme_file;
mod typeface;
mod usage_file;
mod value_edit;
mod view;
mod visuals_file;
mod voice;
mod vst;
mod vst_folders;
mod window_file;
mod workspace;

use std::path::PathBuf;

use gpui_kit::*;

use crate::i18n::Lang;

/// 最小の窓（DESIGN 5.5）。
const MIN_WINDOW_WIDTH: f32 = 900.;
const MIN_WINDOW_HEIGHT: f32 = 600.;

struct Args {
    /// 引数で指定した言語。
    lang: Option<Lang>,
    config_dir: PathBuf,
}

fn parse_args() -> Args {
    let mut lang = None;
    let mut config_dir = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--lang" => {
                lang = match args.next().as_deref() {
                    Some("ja") => Some(Lang::Ja),
                    Some("en") => Some(Lang::En),
                    other => {
                        eprintln!("不明な言語: {other:?}");
                        None
                    }
                }
            }
            "--config-dir" => config_dir = args.next().map(PathBuf::from),
            other => eprintln!("不明な引数: {other}"),
        }
    }
    let config_dir = config_dir.unwrap_or_else(|| {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("com.kuro7983.auralynhost")
    });
    Args { lang, config_dir }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = parse_args();
    log::info!("設定のフォルダ: {}", args.config_dir.display());
    // × はトレイへ隠すだけなので、閉じたつもりでもう一度起動されやすい。2つ目は先の窓を前に出して終わる（#991）。
    if !desktop::claim(&args.config_dir) {
        log::info!("同じ設定のフォルダの Auralyn が動いているので、その窓を前に出して終わります");
        return;
    }
    let lang = args
        .lang
        .or_else(|| locale_file::load(&args.config_dir))
        .unwrap_or(Lang::Ja);
    let config_dir = args.config_dir.clone();
    let theme = theme_file::load(&args.config_dir);
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            shell::bind_keys(cx);
            typeface::install(cx);
            // 部品に組み込みの文言（選ぶ欄の「選択してください」など）も同じ言語にする。
            gpui_kit::component::set_locale(locale_file::code(lang));
            // 保存が無ければ  Windows の明暗に合わせる（ライトならライト、ほかはオーロラ）。
            let theme = theme.unwrap_or(match cx.window_appearance() {
                WindowAppearance::Light | WindowAppearance::VibrantLight => {
                    auralyn_core::design::Theme::Light
                }
                WindowAppearance::Dark | WindowAppearance::VibrantDark => {
                    auralyn_core::design::Theme::Dark
                }
            });
            color::set_theme(theme, cx);
            // 動きを減らす設定は gpui-base が init で読み（`apply_system_reduce_motion`）、起動中の変更は view の tick が読み直す。
            let min_size = size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT));
            let (bounds, display_id) =
                match window_file::open_at(window_file::load(&config_dir).as_ref(), min_size, cx) {
                    Some((bounds, display)) => (bounds, Some(display)),
                    None => (
                        WindowBounds::Windowed(Bounds::centered(
                            None,
                            size(px(1024.), px(768.)),
                            cx,
                        )),
                        None,
                    ),
                };
            let options = WindowOptions {
                window_bounds: Some(bounds),
                display_id,
                window_min_size: Some(min_size),
                titlebar: Some(TitlebarOptions {
                    title: Some("Auralyn".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| launch::Launch::new(lang, config_dir, window, cx))
            })
            .expect("窓を開けません");
            cx.on_window_closed(|cx, _| cx.quit()).detach();
        });
}

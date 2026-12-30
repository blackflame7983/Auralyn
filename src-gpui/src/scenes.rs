//! 設定の画面の「シーンの連動」：OBS でシーンが替わったら、同じ名前のプリセットか、シーンごとに選んだプリセットへ切り替える。
//! 判断は `auralyn-ui-model` の `scene_routing`、保存は `scene_file`。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use auralyn_ui_model::scene_routing::{Issue, Routing, Strategy};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::control::{Button, Checkbox, Input};
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, choices, note, told};
use crate::scene_file;

const STRATEGIES: [(Strategy, &str); 3] = [
    (Strategy::None, keys::SCENE_NONE),
    (Strategy::Profile, keys::SCENE_PROFILE),
    (Strategy::Mode, keys::SCENE_MODE),
];
/// プリセットを選ぶボタンの幅（名前の長さで行がずれないように固定）。
const PRESET_WIDTH: f32 = 168.;

/// 画面での1つの操作（`MainView` が受けて描き直す）。
#[derive(Clone)]
pub enum Edit {
    Strategy(Strategy),
    Enabled(bool),
    Preset(usize, String),
    Add,
    Remove(usize),
    Save,
}

enum Saved {
    Done,
    /// シーン名が空か、同じ名前が2つある。
    Names,
    /// プリセットを選んでいない行がある。
    Preset,
    Failed(String),
}

pub type OnEdit = Rc<dyn Fn(Edit, &mut Window, &mut App)>;

pub struct ScenePanel {
    config_dir: PathBuf,
    /// 保存して効いている連動。
    saved: Routing,
    strategy: Strategy,
    enabled: bool,
    rows: Vec<(Entity<InputState>, String)>,
    /// 選べるプリセットの名前（音づくりの一覧と同じ並び）。
    presets: Vec<String>,
    /// 直前の保存の結果。
    done: Option<Saved>,
}

impl ScenePanel {
    pub fn new<V: 'static>(config_dir: &Path, window: &mut Window, cx: &mut Context<V>) -> Self {
        let saved = scene_file::load(config_dir);
        let rows = saved
            .scenes
            .iter()
            .map(|(name, preset)| {
                let name = name.clone();
                (
                    cx.new(|cx| InputState::new(window, cx).default_value(name)),
                    preset.clone(),
                )
            })
            .collect();
        Self {
            config_dir: config_dir.to_path_buf(),
            strategy: saved.strategy,
            enabled: saved.enabled,
            saved,
            rows,
            presets: Vec::new(),
            done: None,
        }
    }

    /// OBS でシーンが替わったときの切り替え先（そのプリセットがあるかはエンジンが確かめる）。
    pub fn action(&self, scene: &str) -> Option<String> {
        self.saved.action(scene)
    }

    pub fn set_presets(&mut self, presets: Vec<String>) {
        self.presets = presets;
    }

    /// プリセットの名前が変わったら、割り当ても付け替えて保存し直す。
    pub fn rename_preset(&mut self, from: &str, to: &str) {
        for row in &mut self.rows {
            if row.1 == from {
                row.1 = to.to_string();
            }
        }
        if self.saved.rename_preset(from, to) {
            self.resave();
        }
    }

    /// プリセットを消したら、そこへの割り当ても外して保存し直す。
    pub fn drop_preset(&mut self, name: &str) {
        self.rows.retain(|row| row.1 != name);
        if self.saved.drop_preset(name) {
            self.resave();
        }
    }

    fn resave(&mut self) {
        if let Err(e) = scene_file::save(&self.config_dir, &self.saved) {
            self.done = Some(Saved::Failed(e.to_string()));
        }
    }

    pub fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut App) {
        self.done = None;
        match edit {
            Edit::Strategy(strategy) => self.strategy = strategy,
            Edit::Enabled(enabled) => self.enabled = enabled,
            Edit::Preset(index, preset) => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.1 = preset;
                }
            }
            Edit::Add => self
                .rows
                .push((cx.new(|cx| InputState::new(window, cx)), String::new())),
            Edit::Remove(index) => {
                if index < self.rows.len() {
                    self.rows.remove(index);
                }
            }
            Edit::Save => {
                let rows: Vec<(String, String)> = self
                    .rows
                    .iter()
                    .map(|(name, preset)| (name.read(cx).value().to_string(), preset.clone()))
                    .collect();
                self.done = Some(match Routing::checked(self.strategy, self.enabled, &rows) {
                    Err(Issue::Names) => Saved::Names,
                    Err(Issue::Preset) => Saved::Preset,
                    Ok(routing) => match scene_file::save(&self.config_dir, &routing) {
                        Ok(()) => {
                            self.saved = routing;
                            Saved::Done
                        }
                        Err(e) => Saved::Failed(e.to_string()),
                    },
                });
            }
        }
    }

    pub fn render(&self, lang: Lang, on: OnEdit) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(told("scene-lead", core(lang, keys::SCENE_LEAD)))
            .child(choices(
                "scene-strategy",
                lang,
                &STRATEGIES,
                Some(self.strategy),
                {
                    let on = on.clone();
                    move |strategy, window, cx| on(Edit::Strategy(strategy), window, cx)
                },
            ))
            .child(crate::part::check_action(
                "scene-enabled-why",
                Checkbox::new("scene-enabled")
                    .checked(self.enabled && self.strategy != Strategy::None)
                    .disabled(self.strategy == Strategy::None)
                    .label(core(lang, keys::SCENE_ENABLE))
                    .on_click({
                        let on = on.clone();
                        move |checked, window, cx| on(Edit::Enabled(*checked), window, cx)
                    }),
                (self.strategy == Strategy::None).then(|| core(lang, keys::REASON_SCENE_STRATEGY)),
            ))
            .when(self.strategy == Strategy::Mode, |this| {
                this.child(note(core(lang, keys::SCENE_MODE_LEAD)))
                    .children(self.rows.iter().enumerate().map(|(index, (name, preset))| {
                        let on_preset = on.clone();
                        let presets = Rc::new(self.presets.clone());
                        let chosen = preset.clone();
                        let on_remove = on.clone();
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w(px(160.)).child(
                                Input::new(name).aria_label(core_with(
                                    lang,
                                    keys::SCENE_NAME_N,
                                    &[("arg0", &(index + 1))],
                                )),
                            ))
                            .child(
                                div().flex_none().w(px(PRESET_WIDTH)).child(
                                    Button::new(SharedString::from(format!(
                                        "scene-preset-{index}"
                                    )))
                                    .label(if preset.is_empty() {
                                        SharedString::from(core(lang, keys::SCENE_PRESET_CHOOSE))
                                    } else {
                                        SharedString::from(preset.clone())
                                    })
                                    .icon(IconName::Layers)
                                    .outline()
                                    .w_full()
                                    .dropdown_caret(true)
                                    .dropdown_menu(
                                        move |popup, _, _| {
                                            presets.iter().fold(popup, |popup, name| {
                                                let on_preset = on_preset.clone();
                                                let picked = name.clone();
                                                popup.item(
                                                    PopupMenuItem::new(name.clone())
                                                        .checked(*name == chosen)
                                                        .on_click(move |_, window, cx| {
                                                            on_preset(
                                                                Edit::Preset(index, picked.clone()),
                                                                window,
                                                                cx,
                                                            )
                                                        }),
                                                )
                                            })
                                        },
                                    ),
                                ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("scene-remove-{index}")))
                                    .label(core(lang, keys::REMOVE_SHORT))
                                    .accessibility_label(core_with(
                                        lang,
                                        keys::SCENE_REMOVE,
                                        &[("n", &(index + 1))],
                                    ))
                                    .outline()
                                    .on_click(move |_, window, cx| {
                                        on_remove(Edit::Remove(index), window, cx)
                                    }),
                            )
                    }))
                    .child(div().child({
                        let on = on.clone();
                        Button::new("scene-add")
                            .label(core(lang, keys::SCENE_ADD))
                            .accessibility_label(core(lang, keys::SCENE_ADD_NAMED))
                            .outline()
                            .on_click(move |_, window, cx| on(Edit::Add, window, cx))
                    }))
            })
            .child(
                div().child(
                    Button::new("scene-save")
                        .label(core(lang, keys::SCENE_SAVE))
                        .accessibility_label(core(lang, keys::SCENE_SAVE_NAMED))
                        .outline()
                        .on_click(move |_, window, cx| on(Edit::Save, window, cx)),
                ),
            )
            .when_some(self.done.as_ref(), |this, done| {
                let key = match done {
                    Saved::Done => keys::SCENE_SAVED,
                    Saved::Names => keys::SCENE_NAMES,
                    Saved::Preset => keys::SCENE_PRESET_MISSING,
                    Saved::Failed(raw) => {
                        return this.child(crate::part::failed(
                            "scene-save-failed",
                            lang,
                            core(lang, keys::SCENE_SAVE_FAILED),
                            Some(raw),
                        ))
                    }
                };
                this.child(note(core(lang, key)))
            });
        card(core(lang, keys::SCENE_TITLE), div(), body).icon(IconName::Layers)
    }
}

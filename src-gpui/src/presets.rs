//! プリセット（`presets/` のファイル）：VST・ノイズ低減・声の処理をまとめて名前で保存し、切り替える。
//! 音づくりの「プリセット」に出す。行を押すと切り替え、行の操作で上書き・名前の変更・複製・並べ替え・書き出し・削除をする。
//! 一覧に出すもの・並び・名前の規則は `auralyn-ui-model` の `profile`。音楽を聴くホームには、切り替え・直前に戻す・保存と管理への入口の区画を出す。

use std::cell::RefCell;
use std::rc::Rc;

use auralyn_ui_model::profile::{self, Entry, ImportIssue, NameIssue};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{Button, Checkbox, Input};
use crate::engine::{Command, ProfileFile};
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, note, open_file, save_as, told, OnCommand};

/// 行の中で確かめている操作。窓は出さず、行の操作の場所に「はい／キャンセル」を出す。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Overwrite,
    Delete,
}

/// 行の切り替えのボタンの状態：かかっているプリセットの行か、適用の結果を待っているか。
#[derive(Clone, Copy)]
struct RowApply {
    current: bool,
    applying: bool,
}

/// 行の中の、確かめている操作と名前を変えている行。
#[derive(Default)]
struct RowState {
    asking: Option<(String, Ask)>,
    renaming: Option<String>,
}

pub struct PresetsPanel {
    music: bool,
    entries: Vec<Entry>,
    /// 新しく保存する名前。書き換えるたびに描き直し、Enter で保存する（`MainView` が購読する）。
    pub name: Entity<InputState>,
    /// 名前を変えている行の新しい名前。Enter で変える（`MainView` が購読する）。
    pub rename: Entity<InputState>,
    /// 新しく保存するプリセットに VST を含めるか。
    with_vst: Rc<RefCell<bool>>,
    rows: Rc<RefCell<RowState>>,
    /// 直前の操作（適用・上書き・書き出し・読み込み）の結果。
    done: Option<ProfileFile>,
}

impl PresetsPanel {
    pub fn new<V: 'static>(music: bool, window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            music,
            entries: Vec::new(),
            name: cx.new(|cx| InputState::new(window, cx)),
            rename: cx.new(|cx| InputState::new(window, cx)),
            with_vst: Rc::new(RefCell::new(true)),
            rows: Rc::default(),
            done: None,
        }
    }

    /// 一覧を替える。保存した名前が一覧に入ったら、名前の欄を空にする。前の結果は消す（新しい結果は、このあとに届く）。
    /// 確かめていた行・名前を変えていた行が無くなったら、その状態も消す。
    pub fn set(&mut self, entries: Vec<Entry>, window: &mut Window, cx: &mut App) {
        self.done = None;
        let typed = self.name.read(cx).value();
        if profile::save_name(&typed, &entries) == Err(NameIssue::Exists) {
            self.name
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        let mut rows = self.rows.borrow_mut();
        let known = |name: &str| entries.iter().any(|entry| entry.name == name);
        if rows.asking.as_ref().is_some_and(|(name, _)| !known(name)) {
            rows.asking = None;
        }
        if rows.renaming.as_deref().is_some_and(|name| !known(name)) {
            rows.renaming = None;
        }
        drop(rows);
        self.entries = entries;
    }

    pub fn set_done(&mut self, done: ProfileFile) {
        self.done = Some(done);
    }

    /// 命令が失敗したら、前の結果は出さない（成功したように読めるので）。
    pub fn forget_done(&mut self) {
        self.done = None;
    }

    /// 一覧に出すプリセット（名前・VST を含むか）。上の帯の札の一覧に使う。
    pub fn listed(&self) -> Vec<(String, bool)> {
        self.entries
            .iter()
            .filter(|entry| entry.listed())
            .map(|entry| (entry.name.clone(), entry.has_plugins))
            .collect()
    }

    /// 新しく保存する命令。名前が使えなければ作らない。
    pub fn save(&self, cx: &App) -> Option<Command> {
        let typed = self.name.read(cx).value();
        profile::save_name(&typed, &self.entries)
            .ok()
            .map(|name| Command::SaveProfile {
                name,
                with_vst: *self.with_vst.borrow(),
            })
    }

    /// 名前を変える命令。変えている行が無いか、名前が使えなければ作らない。
    pub fn rename(&self, cx: &App) -> Option<Command> {
        let from = self.rows.borrow().renaming.clone()?;
        let typed = self.rename.read(cx).value();
        let to = profile::rename_name(&typed, &from, &self.entries).ok()?;
        self.rows.borrow_mut().renaming = None;
        (to != from).then_some(Command::RenameProfile { from, to })
    }

    /// 音楽を聴くホームに置くプリセットの区画：かかっている名前・押すとすぐ切り替わるボタン・直前に戻す。
    /// 保存と管理は `on_manage`（音づくりのプリセット）へ。プリセットが無くても出す。
    /// `applying` は適用の結果を待っている間（重ねて押させない）。
    pub fn render_music(
        &self,
        lang: Lang,
        current: Option<&str>,
        applying: bool,
        send: OnCommand,
        on_manage: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let names = profile::choices(&self.entries);
        // 「直前に戻す」のあとは退避の名前がかかるので、一覧にある名前だけを出す。
        let current = current.filter(|name| names.iter().any(|known| known == name));
        let backup = profile::backup_name(&self.entries).map(str::to_owned);
        let has_presets = !names.is_empty();
        let manage = Button::new("music-setup-manage")
            .label(core(lang, keys::MUSIC_PRESET_MANAGE))
            .icon(IconName::SlidersHorizontal)
            .ghost()
            .small()
            .on_click(move |_, window, cx| on_manage(window, cx));
        let restore = backup.map(|name| {
            let send = send.clone();
            Button::new("music-setup-restore")
                .label(core(lang, keys::MUSIC_PRESET_RESTORE))
                .icon(IconName::Undo)
                .outline()
                .disabled(applying)
                .on_click(move |_, _, cx| {
                    send(
                        Command::ApplyProfile {
                            name: name.clone(),
                            restore: true,
                        },
                        cx,
                    )
                })
        });
        card(
            core(lang, keys::MUSIC_PLAYBACK),
            manage,
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when(!has_presets, |this| {
                    this.child(note(core(lang, keys::MUSIC_PRESET_EMPTY)))
                })
                .child(
                    div()
                        .id("music-presets")
                        .role(Role::Group)
                        .aria_label(core(lang, keys::MUSIC_PRESET_LABEL))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        // 押すとすぐ切り替わる。かかっているプリセットは色と印で示す。
                        .children(names.iter().map(|name| {
                            let active = current == Some(name.as_str());
                            let button =
                                Button::new(SharedString::from(format!("music-preset-{name}")))
                                    .label(SharedString::from(name.clone()))
                                    .max_w_full()
                                    .disabled(applying)
                                    .toggled(active);
                            let button = if active {
                                button.primary().icon(IconName::Check)
                            } else {
                                button.outline()
                            };
                            let send = send.clone();
                            let name = name.clone();
                            button.on_click(move |_, _, cx| {
                                send(
                                    Command::ApplyProfile {
                                        name: name.clone(),
                                        restore: false,
                                    },
                                    cx,
                                )
                            })
                        }))
                        .children(restore),
                )
                .when_some(
                    self.done
                        .as_ref()
                        .filter(|done| matches!(done, ProfileFile::Applied { .. })),
                    |this, done| this.child(note(done_text(done, lang))),
                ),
        )
        .icon(IconName::ListMusic)
    }

    /// 音づくりの「プリセット」。`current` はかかっているプリセット、`status` は切り替えの様子と復旧（`ModesPanel`）。
    /// `applying` は適用の結果を待っている間（重ねて押させない）。
    pub fn render(
        &self,
        lang: Lang,
        current: Option<&str>,
        applying: bool,
        status: impl IntoElement,
        cx: &App,
        send: OnCommand,
    ) -> impl IntoElement {
        let shown: Vec<&Entry> = self.entries.iter().filter(|entry| entry.listed()).collect();
        let last = shown.len().saturating_sub(1);
        let rows = shown.iter().enumerate().map(|(index, entry)| {
            self.render_row(
                entry,
                index,
                last,
                RowApply {
                    current: current == Some(entry.name.as_str()),
                    applying,
                },
                lang,
                send.clone(),
            )
        });
        let backup = profile::backup_name(&self.entries).map(str::to_owned);
        card(
            core(lang, keys::MODES_TITLE),
            div(),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(status)
                // 切り替えると音が途切れることは、押す前に見えるようにする（退避から戻すときも途切れる）。
                .when(
                    !self.music && (!shown.is_empty() || backup.is_some()),
                    |this| this.child(told("presets-gap", core(lang, keys::MODES_GAP))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .children(rows)
                        .when(shown.is_empty(), |this| {
                            this.child(note(core(lang, keys::SETUPS_EMPTY)))
                        }),
                )
                .child(self.render_save(lang, cx, send.clone()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child({
                            let send = send.clone();
                            Button::new("preset-import")
                                .label(core(lang, keys::SETUPS_IMPORT))
                                .icon(IconName::Upload)
                                .outline()
                                .small()
                                .on_click(move |_, _, cx| {
                                    let send = send.clone();
                                    open_file(cx, move |path, cx| {
                                        send(Command::ImportProfile(path), cx)
                                    });
                                })
                        })
                        // 退避が無くても場所は取っておく（押せないだけ）。
                        .child(
                            Button::new("preset-restore")
                                .label(core(lang, keys::SETUPS_RESTORE))
                                .icon(IconName::Undo)
                                .outline()
                                .small()
                                .disabled(applying || backup.is_none())
                                .on_click(move |_, _, cx| {
                                    if let Some(name) = backup.clone() {
                                        send(
                                            Command::ApplyProfile {
                                                name,
                                                restore: true,
                                            },
                                            cx,
                                        );
                                    }
                                }),
                        ),
                ),
        )
        .icon(IconName::Layers)
        .when(!self.music, |this| {
            this.hint(lang, core(lang, keys::MODES_HINT))
        })
        // 適用・保存・読み込みの結果は、行を空けておかず見出しの下に出す（断ったときは注意の色）。
        .when_some(self.done.as_ref(), |this, done| {
            this.result(
                done_text(done, lang),
                matches!(done, ProfileFile::NotImported(_)),
            )
        })
    }

    /// 1行。高さは固定で、操作の場所も幅を固定する（確かめ・名前の変更で入れ替わっても行が動かない）。
    fn render_row(
        &self,
        entry: &Entry,
        index: usize,
        last: usize,
        RowApply { current, applying }: RowApply,
        lang: Lang,
        send: OnCommand,
    ) -> impl IntoElement {
        let name = entry.name.clone();
        let named =
            |key: &'static str| SharedString::from(core_with(lang, key, &[("name", &name)]));
        let id = |suffix: &str| SharedString::from(format!("preset-{suffix}-{index}"));
        let rows = self.rows.borrow();
        let renaming = rows.renaming.as_deref() == Some(name.as_str());
        let asking = rows
            .asking
            .as_ref()
            .filter(|(asked, _)| *asked == name)
            .map(|(_, ask)| *ask);
        drop(rows);
        let apply = {
            let send = send.clone();
            let name = name.clone();
            move |cx: &mut App| {
                // 行の名前を押す道もここを通るので、待つ間はここで止める。
                if applying {
                    return;
                }
                send(
                    Command::ApplyProfile {
                        name: name.clone(),
                        restore: false,
                    },
                    cx,
                )
            }
        };
        let label: AnyElement = if renaming {
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&self.rename).small())
                .into_any_element()
        } else {
            let apply = apply.clone();
            div()
                .id(id("name"))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(move |_, _, cx| apply(cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(current, |this| this.font_weight(FontWeight::MEDIUM))
                        .child(name.clone()),
                )
                .into_any_element()
        };
        let actions: AnyElement = match (renaming, asking) {
            (true, _) => self
                .render_rename_actions(&name, index, lang, send)
                .into_any_element(),
            (false, Some(ask)) => self
                .render_ask(&name, ask, index, lang, send)
                .into_any_element(),
            (false, None) if self.music => self
                .render_actions_menu(entry, index, last, lang, send)
                .into_any_element(),
            (false, None) => self
                .render_actions(entry, index, last, lang, send)
                .into_any_element(),
        };
        div()
            .id(id("row"))
            .h_8()
            .px_1()
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(color::radius("md")))
            .when(current, |this| {
                this.bg(color::primary().opacity(color::opacity("tint")))
            })
            .hover(|style| style.bg(color::track()))
            .child(
                Button::new(id("apply"))
                    .icon(if current {
                        IconName::Check
                    } else {
                        IconName::Play
                    })
                    .ghost()
                    .small()
                    .disabled(current || applying)
                    .tooltip(named(if current {
                        keys::PRESET_CURRENT_NAMED
                    } else {
                        keys::PRESET_APPLY_NAMED
                    }))
                    .accessibility_label(named(keys::PRESET_APPLY_NAMED))
                    .on_click(move |_, _, cx| apply(cx)),
            )
            .child(label)
            // VST を含む印と役目の札は、無くても場所を取る（名前の右端がそろうように）。
            .child(
                div()
                    .id(id("vst"))
                    .w_5()
                    .flex()
                    .justify_center()
                    .text_color(color::muted())
                    .when(entry.has_plugins, |this| {
                        let tip = SharedString::from(core(lang, keys::PRESET_HAS_VST));
                        this.child(Icon::new(IconName::Puzzle).xsmall())
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .when(!self.music || renaming || asking.is_some(), |this| {
                        this.w(px(ACTIONS_WIDTH))
                    })
                    .flex()
                    .justify_end()
                    .child(actions),
            )
    }

    /// 音楽鑑賞のプリセット行の操作：7つのアイコンを行に並べず、`⋯` メニューへ集約する。
    fn render_actions_menu(
        &self,
        entry: &Entry,
        index: usize,
        last: usize,
        lang: Lang,
        send: OnCommand,
    ) -> impl IntoElement {
        let name = entry.name.clone();
        let full = profile::choices(&self.entries).len() >= profile::MAX_PRESETS;
        let named =
            |key: &'static str| SharedString::from(core_with(lang, key, &[("name", &name)]));
        let rows = self.rows.clone();
        let rename_input = self.rename.clone();
        let menu_label = SharedString::from(core(lang, keys::MUSIC_PRESET_MANAGE));
        let overwrite_label = named(keys::PRESET_OVERWRITE_NAMED);
        let rename_label = named(keys::PRESET_RENAME_NAMED);
        let duplicate_label = named(keys::PRESET_DUPLICATE_NAMED);
        let up_label = named(keys::PRESET_UP_NAMED);
        let down_label = named(keys::PRESET_DOWN_NAMED);
        let export_label = named(keys::PRESET_EXPORT_NAMED);
        let delete_label = named(keys::PRESET_DELETE_NAMED);
        Button::new(SharedString::from(format!("preset-menu-{index}")))
            .icon(IconName::Ellipsis)
            .ghost()
            .small()
            .tooltip(menu_label.clone())
            .accessibility_label(menu_label)
            .dropdown_menu(move |popup, _, _| {
                let ask = |kind: Ask| {
                    let rows = rows.clone();
                    let name = name.clone();
                    move |_: &ClickEvent, window: &mut Window, _: &mut App| {
                        rows.borrow_mut().asking = Some((name.clone(), kind));
                        window.refresh();
                    }
                };
                let shift = |up: bool| {
                    let send = send.clone();
                    let name = name.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        send(
                            Command::MoveProfile {
                                name: name.clone(),
                                up,
                            },
                            cx,
                        )
                    }
                };
                popup
                    .item(
                        PopupMenuItem::new(overwrite_label.clone())
                            .icon(IconName::Save)
                            .on_click(ask(Ask::Overwrite)),
                    )
                    .item(
                        PopupMenuItem::new(rename_label.clone())
                            .icon(IconName::Pencil)
                            .on_click({
                                let rows = rows.clone();
                                let input = rename_input.clone();
                                let name = name.clone();
                                move |_, window, cx| {
                                    rows.borrow_mut().renaming = Some(name.clone());
                                    rows.borrow_mut().asking = None;
                                    input.update(cx, |state, cx| {
                                        state.set_value(name.clone(), window, cx)
                                    });
                                    let focus = input.read(cx).focus_handle(cx);
                                    window.focus(&focus, cx);
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new(duplicate_label.clone())
                            .icon(IconName::Copy)
                            .disabled(full)
                            .on_click({
                                let send = send.clone();
                                let name = name.clone();
                                move |_, _, cx| send(Command::DuplicateProfile(name.clone()), cx)
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(up_label.clone())
                            .icon(IconName::ArrowUp)
                            .disabled(index == 0)
                            .on_click(shift(true)),
                    )
                    .item(
                        PopupMenuItem::new(down_label.clone())
                            .icon(IconName::ArrowDown)
                            .disabled(index == last)
                            .on_click(shift(false)),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(export_label.clone())
                            .icon(IconName::Download)
                            .on_click({
                                let send = send.clone();
                                let name = name.clone();
                                move |_, _, cx| {
                                    let name = name.clone();
                                    let send = send.clone();
                                    let file = format!("{name}.auralyn-preset.json");
                                    save_as(file, cx, move |path, cx| {
                                        send(Command::ExportProfile { name, path }, cx)
                                    });
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new(delete_label.clone())
                            .icon(IconName::Trash)
                            .on_click(ask(Ask::Delete)),
                    )
            })
    }

    fn render_actions(
        &self,
        entry: &Entry,
        index: usize,
        last: usize,
        lang: Lang,
        send: OnCommand,
    ) -> impl IntoElement {
        let name = entry.name.clone();
        // 数の上限では複製できない。
        let full = profile::choices(&self.entries).len() >= profile::MAX_PRESETS;
        let named =
            |key: &'static str| SharedString::from(core_with(lang, key, &[("name", &name)]));
        let icon = |suffix: &str, icon: IconName, label: SharedString| {
            Button::new(SharedString::from(format!("preset-{suffix}-{index}")))
                .icon(icon)
                .ghost()
                .small()
                .tooltip(label.clone())
                .accessibility_label(label)
        };
        let ask = |kind: Ask| {
            let rows = self.rows.clone();
            let name = name.clone();
            move |_: &ClickEvent, window: &mut Window, _: &mut App| {
                rows.borrow_mut().asking = Some((name.clone(), kind));
                window.refresh();
            }
        };
        let shift = |up: bool| {
            let send = send.clone();
            let name = name.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                send(
                    Command::MoveProfile {
                        name: name.clone(),
                        up,
                    },
                    cx,
                )
            }
        };
        div()
            .flex()
            .items_center()
            .child(
                icon(
                    "overwrite",
                    IconName::Save,
                    named(keys::PRESET_OVERWRITE_NAMED),
                )
                .on_click(ask(Ask::Overwrite)),
            )
            .child(
                icon("rename", IconName::Pencil, named(keys::PRESET_RENAME_NAMED)).on_click({
                    let rows = self.rows.clone();
                    let input = self.rename.clone();
                    let name = name.clone();
                    move |_, window, cx| {
                        rows.borrow_mut().renaming = Some(name.clone());
                        rows.borrow_mut().asking = None;
                        input.update(cx, |state, cx| state.set_value(name.clone(), window, cx));
                        let focus = input.read(cx).focus_handle(cx);
                        window.focus(&focus, cx);
                    }
                }),
            )
            .child(
                icon(
                    "duplicate",
                    IconName::Copy,
                    named(keys::PRESET_DUPLICATE_NAMED),
                )
                .disabled(full)
                .on_click({
                    let send = send.clone();
                    let name = name.clone();
                    move |_, _, cx| send(Command::DuplicateProfile(name.clone()), cx)
                }),
            )
            .child(
                icon("up", IconName::ArrowUp, named(keys::PRESET_UP_NAMED))
                    .disabled(index == 0)
                    .on_click(shift(true)),
            )
            .child(
                icon("down", IconName::ArrowDown, named(keys::PRESET_DOWN_NAMED))
                    .disabled(index == last)
                    .on_click(shift(false)),
            )
            .child(
                icon(
                    "export",
                    IconName::Download,
                    named(keys::PRESET_EXPORT_NAMED),
                )
                .on_click({
                    let send = send.clone();
                    let name = name.clone();
                    move |_, _, cx| {
                        let name = name.clone();
                        let send = send.clone();
                        let file = format!("{name}.auralyn-preset.json");
                        save_as(file, cx, move |path, cx| {
                            send(Command::ExportProfile { name, path }, cx)
                        });
                    }
                }),
            )
            .child(
                icon("delete", IconName::Trash, named(keys::PRESET_DELETE_NAMED))
                    .on_click(ask(Ask::Delete)),
            )
    }

    /// 上書き・削除を行の中で確かめる。
    fn render_ask(
        &self,
        name: &str,
        ask: Ask,
        index: usize,
        lang: Lang,
        send: OnCommand,
    ) -> impl IntoElement {
        let command = match ask {
            Ask::Overwrite => Command::OverwriteProfile(name.to_owned()),
            Ask::Delete => Command::DeleteProfile(name.to_owned()),
        };
        let yes = {
            let rows = self.rows.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                rows.borrow_mut().asking = None;
                send(command.clone(), cx);
            }
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .when(ask == Ask::Delete, |this| {
                        this.text_color(color::destructive_text())
                    })
                    .child(core(
                        lang,
                        match ask {
                            Ask::Overwrite => keys::PRESET_ASK_OVERWRITE,
                            Ask::Delete => keys::PRESET_ASK_DELETE,
                        },
                    )),
            )
            .child(
                Button::new(SharedString::from(format!("preset-yes-{index}")))
                    .label(core(lang, keys::PRESET_YES))
                    .when(ask == Ask::Delete, |this| this.danger())
                    .when(ask == Ask::Overwrite, |this| this.outline())
                    .xsmall()
                    .on_click(yes),
            )
            .child(cancel(&self.rows, index, lang))
    }

    fn render_rename_actions(
        &self,
        from: &str,
        index: usize,
        lang: Lang,
        send: OnCommand,
    ) -> impl IntoElement {
        let typed = self.rename.clone();
        let rows = self.rows.clone();
        let entries = self.entries.clone();
        let from = from.to_owned();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new(SharedString::from(format!("preset-rename-ok-{index}")))
                    .label(core(lang, keys::PRESET_RENAME_OK))
                    .outline()
                    .xsmall()
                    .on_click(move |_, _, cx| {
                        let input = typed.read(cx).value();
                        let Ok(to) = profile::rename_name(&input, &from, &entries) else {
                            return;
                        };
                        rows.borrow_mut().renaming = None;
                        if to != from {
                            send(
                                Command::RenameProfile {
                                    from: from.clone(),
                                    to,
                                },
                                cx,
                            );
                        }
                    }),
            )
            .child(cancel(&self.rows, index, lang))
    }

    /// 新しく保存する欄：名前・VSTも切り替える・保存。押せないときの理由は「名前」の右に出す。
    fn render_save(&self, lang: Lang, cx: &App, send: OnCommand) -> impl IntoElement {
        let typed = self.name.read(cx).value();
        let rename_issue = self.rows.borrow().renaming.as_ref().and_then(|from| {
            let input = self.rename.read(cx).value();
            // 空の理由は「名前を入れると保存できます」で、下の欄の話になるので出さない。
            profile::rename_name(&input, from, &self.entries)
                .err()
                .filter(|issue| *issue != NameIssue::Empty)
        });
        // 名前を変えている行の理由を先に出す（下の欄は空のことが多いので）。
        let issue = rename_issue
            .or_else(|| profile::save_name(&typed, &self.entries).err())
            .and_then(|issue| issue_text(issue, lang));
        let save = self.save(cx);
        let with_vst = *self.with_vst.borrow();
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .pt_3()
            .border_t_1()
            .border_color(color::border())
            // 名前を使えない理由は、行を空けておかず「名前」の右に出す（高さを固定し、下の行を動かさない）。
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h_5()
                    .child(
                        div()
                            .flex_none()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(core(lang, keys::SETUPS_NAME)),
                    )
                    .when_some(issue, |this, issue| {
                        this.child(crate::part::why("preset-name-issue", issue))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(color::width("flex-min"))
                            .child(Input::new(&self.name)),
                    )
                    .when(!self.music, |this| {
                        this.child(
                            Checkbox::new("preset-with-vst")
                                .checked(with_vst)
                                .label(core(lang, keys::PRESET_WITH_VST))
                                .on_click({
                                    let with_vst = self.with_vst.clone();
                                    move |checked, window, _| {
                                        *with_vst.borrow_mut() = *checked;
                                        window.refresh();
                                    }
                                }),
                        )
                    })
                    .child(
                        Button::new("preset-save")
                            .label(core(lang, keys::SETUPS_SAVE))
                            .outline()
                            .disabled(save.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(command) = save.clone() {
                                    send(command, cx);
                                }
                            }),
                    ),
            )
    }
}

/// 操作の場所の幅。アイコン7つ分（確かめ・名前の変更のボタンもこの中に収める）。
const ACTIONS_WIDTH: f32 = 168.;

fn cancel(rows: &Rc<RefCell<RowState>>, index: usize, lang: Lang) -> Button {
    let rows = rows.clone();
    Button::new(SharedString::from(format!("preset-cancel-{index}")))
        .label(core(lang, keys::CANCEL))
        .ghost()
        .xsmall()
        .on_click(move |_, window, _| {
            let mut rows = rows.borrow_mut();
            rows.asking = None;
            rows.renaming = None;
            window.refresh();
        })
}

/// 名前を使えない理由。何も書いていないときも、「保存」を押せるようにする方法を出す。
fn issue_text(issue: NameIssue, lang: Lang) -> Option<String> {
    match issue {
        NameIssue::Empty => Some(core(lang, keys::PRESET_NAME_NEEDED).to_owned()),
        NameIssue::Exists => Some(core(lang, keys::SETUPS_EXISTS).to_owned()),
        NameIssue::TooLong => Some(limit(lang, keys::SETUPS_TOO_LONG, profile::MAX_NAME_CHARS)),
        NameIssue::Full => Some(limit(lang, keys::SETUPS_FULL, profile::MAX_PRESETS)),
    }
}

fn done_text(done: &ProfileFile, lang: Lang) -> String {
    match done {
        ProfileFile::Applied { restore: true, .. } => core(lang, keys::SETUPS_RESTORED).to_owned(),
        ProfileFile::Applied { name, .. } => {
            core_with(lang, keys::SETUPS_APPLIED, &[("name", name)])
        }
        ProfileFile::Overwritten(name) => {
            core_with(lang, keys::PRESET_OVERWRITTEN, &[("name", name)])
        }
        ProfileFile::Duplicated { to, .. } => {
            core_with(lang, keys::PRESET_DUPLICATED, &[("name", to)])
        }
        ProfileFile::Exported(name) => core_with(lang, keys::SETUPS_EXPORTED, &[("arg0", name)]),
        ProfileFile::Imported(name) => core_with(lang, keys::SETUPS_IMPORTED, &[("arg0", name)]),
        ProfileFile::NotImported(ImportIssue::Exists(name)) => {
            core_with(lang, keys::SETUPS_IMPORT_EXISTS, &[("arg0", name)])
        }
        ProfileFile::NotImported(ImportIssue::NothingToApply) => {
            core(lang, keys::SETUPS_IMPORT_NOTHING).to_owned()
        }
        ProfileFile::NotImported(ImportIssue::Invalid) => {
            core(lang, keys::SETUPS_IMPORT_INVALID).to_owned()
        }
        ProfileFile::NotImported(ImportIssue::TooLong) => {
            limit(lang, keys::SETUPS_IMPORT_TOO_LONG, profile::MAX_NAME_CHARS)
        }
        ProfileFile::NotImported(ImportIssue::Full) => {
            limit(lang, keys::SETUPS_IMPORT_FULL, profile::MAX_PRESETS)
        }
    }
}

fn limit(lang: Lang, key: &'static str, max: usize) -> String {
    core_with(lang, key, &[("max", &max.to_string())])
}

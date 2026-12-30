//! 設定の画面。区切り（声は子の列、音楽鑑賞は上部のタブ）と並びは `auralyn-ui-model` の `settings`。
//! 表示言語・外観（テーマ）・オーロラと波形の演出、Windows との連携（トレイ・グローバルショートカット）の状態と、版。診断（稼働統計）と、読み込みを止めた VST のリセット。
//! ヘルプ（困ったとき：症状ごとの次の1手と、公式サイトのドキュメントへのリンク）と、言葉の意味（user-docs の用語集から）。
//! Windows の起動時にアプリを開く設定・更新・音声処理の調整・再起動は、まだこの画面に無い。数え方の規則は `auralyn-ui-model` の `diagnostics`。

use auralyn_core::design::Theme;
use auralyn_core::stability::{
    BufferStep, StabilityRecommendation, StabilityReport, StabilityStatus, TrialVerdict,
};
use auralyn_ui_model::buffer_trial::{TrialBlocker, TrialPhase};
use auralyn_ui_model::diagnostics::{self, Stats};
use std::rc::Rc;
use std::sync::LazyLock;

use auralyn_ui_model::docs::{self, Guide, Term, Trouble};
use auralyn_ui_model::settings::Section;
use auralyn_ui_model::start_failure::StartFailure;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{ButtonVariant, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{Button, Switch};
use crate::engine::Command;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{
    card, note, noted, paragraphs, segment, segment_of, told, with_hint, Fold, OnCommand,
};

const LANGS: [(Lang, &str); 2] = [(Lang::Ja, "日本語"), (Lang::En, "English")];

/// 子の列・タブに出す区切りの名前。
pub fn label(section: Section) -> &'static str {
    match section {
        Section::General => keys::SETTINGS_GENERAL,
        Section::Appearance => keys::APPEARANCE,
        Section::Obs => keys::SETTINGS_OBS,
        Section::Shortcuts => keys::SETTINGS_SHORTCUTS,
        Section::System => keys::SETTINGS_SYSTEM,
        Section::Help => keys::RAIL_HELP,
        Section::Connect => keys::RAIL_CONNECT,
        Section::Plugins => keys::PLUGINS_TITLE,
    }
}

/// 音楽鑑賞の設定の上部のタブ。題名の代わりに置く。
pub fn tabs(
    lang: Lang,
    current: Section,
    on_pick: impl Fn(Section, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    segment(
        "settings-tabs",
        lang,
        &Section::MUSIC_TABS.map(|section| (section, label(section))),
        Some(current),
        on_pick,
    )
}

pub fn version(lang: Lang) -> impl IntoElement {
    note(format!(
        "{} {}",
        core(lang, keys::VERSION).trim(),
        env!("CARGO_PKG_VERSION")
    ))
}

pub fn language(
    lang: Lang,
    on_lang: impl Fn(Lang, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    card(
        core(lang, keys::LANGUAGE),
        div(),
        div().flex().flex_col().gap_2().child(segment_of(
            "language",
            LANGS.map(|(value, label)| (value, SharedString::new_static(label))),
            Some(lang),
            on_lang,
        )),
    )
    .icon(IconName::Languages)
    .hint(lang, core(lang, keys::LANGUAGE_PARTIAL))
}

/// `tray` は、使えないときの理由。
pub fn desktop(lang: Lang, tray: Option<&str>) -> impl IntoElement {
    card(
        core(lang, keys::DESKTOP),
        div(),
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(status(lang, keys::TRAY, tray))
            .when(tray.is_none(), |this| {
                this.child(note(core(lang, keys::QUIT_HELP)))
            }),
    )
    .icon(IconName::Monitor)
}

const THEMES: [(Theme, &str, &str); 3] = [
    (Theme::Light, keys::THEME_LIGHT, keys::THEME_LIGHT_BODY),
    (Theme::Dark, keys::THEME_DARK, keys::THEME_DARK_BODY),
    (Theme::Gaming, keys::THEME_GAMING, keys::THEME_GAMING_BODY),
];

/// 外観：テーマを選ぶ（3つ）。この版は色だけを替える。
/// 音楽鑑賞ではテーマの説明文を `ⓘ` に収め、画面は選択とヘルプリンクだけに絞る。
pub fn appearance(
    lang: Lang,
    theme: Theme,
    music: bool,
    on_theme: impl Fn(Theme, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let body = THEMES
        .iter()
        .find(|(value, _, _)| *value == theme)
        .map(|(_, _, body)| core(lang, body));
    let hint = if music {
        match body {
            Some(body) => format!("{}\n\n{body}", core(lang, keys::THEME_NOTE)),
            None => core(lang, keys::THEME_NOTE).to_owned(),
        }
    } else {
        core(lang, keys::THEME_NOTE).to_owned()
    };
    card(
        core(lang, keys::APPEARANCE),
        div(),
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(core(lang, keys::THEME_TITLE)),
            )
            .child(segment(
                "theme",
                lang,
                &THEMES.map(|(value, label, _)| (value, label)),
                Some(theme),
                on_theme,
            ))
            .when(!music, |this| this.children(body.map(note)))
            .child(div().child(doc_link(
                "help-appearance".into(),
                core(lang, keys::HELP_MORE),
                Some(core(lang, keys::APPEARANCE)),
                docs::APPEARANCE,
                lang,
            ))),
    )
    .icon(IconName::Palette)
    .hint(lang, hint)
}

/// オーロラと波形を出すか。OFF にしても操作は変わらない。補記は `ⓘ` に収めてカードを1行に保つ。
pub fn visuals(
    lang: Lang,
    enabled: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    card(
        core(lang, keys::VISUALS_TITLE),
        Switch::new("visuals-toggle")
            .checked(enabled)
            .accessibility_label(core(lang, keys::VISUALS_TITLE))
            .on_click(move |on, window, cx| on_toggle(*on, window, cx)),
        told("visuals-note", core(lang, keys::VISUALS_NOTE)),
    )
    .icon(IconName::Sparkles)
}

/// 音楽鑑賞で起動したときに、音声を自動で始めるか（はじめは OFF）。条件の補記は `ⓘ` に収める。
pub fn startup_music(
    lang: Lang,
    enabled: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    card(
        core(lang, keys::AUTOSTART_TITLE),
        Switch::new("autostart-music-toggle")
            .checked(enabled)
            .accessibility_label(core(lang, keys::AUTOSTART_TITLE))
            .on_click(move |on, window, cx| on_toggle(*on, window, cx)),
        div(),
    )
    .icon(IconName::Play)
    .hint(lang, core(lang, keys::AUTOSTART_NOTE))
}

/// 1行：名前と、使えるか（使えないなら理由）。
fn status(lang: Lang, name: &'static str, error: Option<&str>) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .gap_3()
        .text_sm()
        .child(div().flex_none().child(core(lang, name)))
        .child(match error {
            Some(raw) => crate::part::failed(name, lang, core(lang, keys::UNAVAILABLE), Some(raw)),
            None => div().min_w_0().child(core(lang, keys::READY)),
        })
}

/// 画面の中のキー（#985）。変えられないので一覧だけ。
pub fn app_keys(lang: Lang, music: bool) -> impl IntoElement {
    card(
        core(lang, keys::APP_KEYS),
        div(),
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(crate::shell::app_keys(lang, music).map(|(name, key)| {
                div()
                    .flex()
                    .justify_between()
                    .gap_3()
                    .text_sm()
                    .child(div().min_w_0().child(name))
                    .child(div().flex_none().text_color(color::muted()).child(key))
            })),
    )
    .icon(IconName::Keyboard)
}

/// 音切れの改善（バッファの試行）の操作（音楽鑑賞の設定＞接続）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialAction {
    Start(u32),
    Keep,
    Rollback,
    RetryStats,
    Remeasure,
    IsolateVst,
    Dismiss,
}

/// バッファ段階試行の描画入力。
pub struct BufferTrialPanel<'a> {
    pub report: &'a StabilityReport,
    /// いまの接続で試せる1段大きいバッファ。
    pub step: &'a BufferStep,
    /// 試すバッファ、または試せない理由。
    pub start: Result<u32, TrialBlocker>,
    pub phase: &'a TrialPhase,
    pub can_isolate_vst: bool,
    pub locked: bool,
}

pub type OnTrialAction = Rc<dyn Fn(TrialAction, &mut Window, &mut App)>;

/// 診断：稼働統計。`stats` が `None` なら読めなかった（音声が止まっているときは、すべて 0 として読める）。
/// 普段は畳んでおき、直近の音切れの警告があるときと、右の列の「音声処理の詳細」から来たときに開く。
pub fn diagnostics(
    lang: Lang,
    stats: Option<&Stats>,
    fold: &Fold,
    send: OnCommand,
) -> impl IntoElement {
    let value = |read: fn(&Stats) -> String| stats.map_or_else(|| "-".to_owned(), read);
    let health = stats.and_then(|s| s.health);
    let warns = health.is_some_and(|h| h.warns());
    let summary = stats.map(|s| format!("{}: {}", core(lang, keys::DIAG_GLITCHES), s.glitches));
    card(
        core(lang, keys::DIAG_TITLE),
        Button::new("diag-refresh")
            .label(core(lang, keys::DIAG_REFRESH))
            .icon(IconName::RefreshCw)
            .outline()
            .on_click(move |_, _, cx| send(Command::ReadStats, cx)),
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(row(
                lang,
                keys::DIAG_LOADED,
                value(|s| s.loaded.to_string()),
            ))
            .child(row(
                lang,
                keys::DIAG_ENABLED,
                value(|s| s.enabled.to_string()),
            ))
            .child(row(
                lang,
                keys::DIAG_PENDING,
                value(|s| s.pending_unload.to_string()),
            ))
            .child(row(
                lang,
                keys::DIAG_BURNED,
                value(|s| s.burned.to_string()),
            ))
            .child(row(
                lang,
                keys::DIAG_ADDED_DELAY,
                stats.and_then(Stats::added_delay).map_or_else(
                    || "-".to_owned(),
                    |(ms, samples)| {
                        core_with(
                            lang,
                            keys::DIAG_ADDED_DELAY_VALUE,
                            &[("ms", &ms), ("samples", &samples)],
                        )
                    },
                ),
            ))
            .child(row(lang, keys::DIAG_JITTER, value(Stats::jitter)))
            .child(row(
                lang,
                keys::DIAG_GLITCHES,
                value(|s| s.glitches.to_string()),
            ))
            .child(row(
                lang,
                keys::DIAG_RECENT_LABEL,
                health.map_or_else(
                    || "-".to_owned(),
                    |h| {
                        core_with(
                            lang,
                            keys::DIAG_RECENT,
                            &[
                                ("window", &h.window_secs),
                                ("late", &h.recent_late),
                                ("underflow", &h.recent_underflow),
                            ],
                        )
                    },
                ),
            ))
            .when(warns, |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(color::warning())
                        .child(core(lang, keys::DIAG_RECENT_HIGH)),
                )
            }),
    )
    .icon(IconName::Stethoscope)
    .hint(
        lang,
        paragraphs(lang, &[keys::DIAG_ADDED_DELAY_NOTE, keys::DIAG_RECENT_NOTE]),
    )
    .fold(fold, warns)
    .when_some(summary, |card, text| card.summary(text))
}

/// 音切れの改善：1段大きいバッファを、保存せずに試す（音楽鑑賞の設定＞接続）。
/// 普段は畳んでおき、直近の音切れの警告があるときと試している間は開いたままにする。
pub fn buffer_trial(
    lang: Lang,
    panel: BufferTrialPanel<'_>,
    fold: &Fold,
    on_trial: OnTrialAction,
) -> impl IntoElement {
    let warns = panel.report.status == StabilityStatus::Warning;
    let attention = warns || !matches!(panel.phase, TrialPhase::Idle);
    // 切り分けは、有効なVSTがあって外していないときだけ勧める。押せないのは、開始・停止の途中かロック中。
    let isolate_blocked = if !panel.can_isolate_vst {
        Some(keys::MUSIC_REASON_BUSY)
    } else {
        panel.locked.then_some(keys::REASON_LOCKED)
    }
    .map(|key| core(lang, key).to_owned());
    let mut box_el = div().flex().flex_col().gap_1p5();

    match panel.phase {
        TrialPhase::Idle => {
            let isolates =
                panel.report.recommendation == Some(StabilityRecommendation::IsolateVstLoad);
            let start = panel.start.as_ref().ok().copied();
            let beside = trial_note(lang, &panel.start);
            box_el = match panel.step {
                BufferStep::Try(step) => {
                    let button = Button::new("music-trial-start")
                        .label(core(lang, keys::MUSIC_TRIAL_START))
                        .icon(IconName::Play)
                        .small()
                        .disabled(start.is_none())
                        .on_click(move |_, window, cx| {
                            if let Some(next) = start {
                                on_trial(TrialAction::Start(next), window, cx)
                            }
                        });
                    box_el
                        .child(note(core_with(
                            lang,
                            keys::MUSIC_TRIAL_PROPOSE,
                            &[
                                ("current", &step.current_buffer_size),
                                ("next", &step.proposed_buffer_size),
                                ("ms", &format!("{:.1}", step.added_latency_ms)),
                            ],
                        )))
                        .child(noted(
                            if warns {
                                button.primary()
                            } else {
                                button.outline()
                            },
                            Some(beside),
                        ))
                }
                _ if isolates => box_el
                    .child(note(core(lang, keys::MUSIC_TRIAL_ISOLATE_HINT)))
                    .child(noted(
                        Button::new("music-trial-isolate-idle")
                            .label(core(lang, keys::MUSIC_TRIAL_ISOLATE_VST))
                            .outline()
                            .small()
                            .disabled(isolate_blocked.is_some())
                            .on_click(move |_, window, cx| {
                                on_trial(TrialAction::IsolateVst, window, cx)
                            }),
                        isolate_blocked,
                    )),
                _ => box_el.child(note(beside)),
            };
        }
        TrialPhase::StartingTrial { .. } => {
            box_el = box_el.child(note(core(lang, keys::MUSIC_TRIAL_STARTING)));
        }
        TrialPhase::DriverFixed {
            requested_buffer,
            actual_buffer,
            is_asio,
        } => {
            let key = if *is_asio {
                keys::MUSIC_TRIAL_FIXED_DRIVER
            } else {
                keys::MUSIC_TRIAL_FIXED_FALLBACK
            };
            box_el = box_el
                .child(note(core_with(
                    lang,
                    key,
                    &[("requested", requested_buffer), ("actual", actual_buffer)],
                )))
                .child(
                    div().flex().flex_wrap().gap_1p5().child(
                        Button::new("music-trial-fixed-dismiss")
                            .label(core(lang, keys::MUSIC_TRIAL_DISMISS))
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| {
                                on_trial(TrialAction::Dismiss, window, cx)
                            }),
                    ),
                );
        }
        TrialPhase::Measuring {
            actual_buffer,
            active_secs,
            target_secs,
            latest_late,
            latest_underflow,
            ..
        } => {
            let done = active_secs.floor().max(0.0) as u32;
            let target = target_secs.round().max(1.0) as u32;
            box_el = box_el
                .child(div().text_sm().child(core_with(
                    lang,
                    keys::MUSIC_TRIAL_MEASURING,
                    &[
                        ("done", &done),
                        ("target", &target),
                        ("buffer", actual_buffer),
                    ],
                )))
                .child(note(core_with(
                    lang,
                    keys::MUSIC_TRIAL_MEASURING_LIVE,
                    &[("late", latest_late), ("underflow", latest_underflow)],
                )))
                .child(
                    div().flex().flex_wrap().gap_1p5().child(
                        Button::new("music-trial-cancel-rollback")
                            .label(core(lang, keys::MUSIC_TRIAL_ROLLBACK))
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| {
                                on_trial(TrialAction::Rollback, window, cx)
                            }),
                    ),
                );
        }
        TrialPhase::AwaitingFinalStats { .. } => {
            box_el = box_el
                .child(note(core(lang, keys::MUSIC_TRIAL_AWAITING_FINAL)))
                .child(
                    div().flex().flex_wrap().gap_1p5().child(
                        Button::new("music-trial-await-rollback")
                            .label(core(lang, keys::MUSIC_TRIAL_ROLLBACK))
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| {
                                on_trial(TrialAction::Rollback, window, cx)
                            }),
                    ),
                );
        }
        TrialPhase::StatsUnavailable { .. } => {
            box_el = box_el
                .child(note(core(lang, keys::MUSIC_TRIAL_STATS_UNAVAILABLE)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            Button::new("music-trial-retry-stats")
                                .label(core(lang, keys::MUSIC_TRIAL_RETRY_STATS))
                                .primary()
                                .small()
                                .on_click({
                                    let on_trial = on_trial.clone();
                                    move |_, window, cx| {
                                        on_trial(TrialAction::RetryStats, window, cx)
                                    }
                                }),
                        )
                        .child(
                            Button::new("music-trial-unavail-rollback")
                                .label(core(lang, keys::MUSIC_TRIAL_ROLLBACK))
                                .outline()
                                .small()
                                .on_click(move |_, window, cx| {
                                    on_trial(TrialAction::Rollback, window, cx)
                                }),
                        ),
                );
        }
        TrialPhase::Invalidated { .. } => {
            box_el = box_el
                .child(note(core(lang, keys::MUSIC_TRIAL_INVALIDATED)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            Button::new("music-trial-remeasure")
                                .label(core(lang, keys::MUSIC_TRIAL_REMEASURE))
                                .primary()
                                .small()
                                .on_click({
                                    let on_trial = on_trial.clone();
                                    move |_, window, cx| {
                                        on_trial(TrialAction::Remeasure, window, cx)
                                    }
                                }),
                        )
                        .child(
                            Button::new("music-trial-invalid-rollback")
                                .label(core(lang, keys::MUSIC_TRIAL_ROLLBACK))
                                .outline()
                                .small()
                                .on_click(move |_, window, cx| {
                                    on_trial(TrialAction::Rollback, window, cx)
                                }),
                        ),
                );
        }
        TrialPhase::Comparing {
            before,
            after,
            verdict,
            ..
        }
        | TrialPhase::CommitFailed {
            before,
            after,
            verdict,
            ..
        } => {
            if let TrialPhase::CommitFailed { message, .. } = panel.phase {
                box_el = box_el.child(crate::part::failed(
                    "music-trial-commit-failed",
                    lang,
                    core(lang, keys::MUSIC_TRIAL_COMMIT_FAILED),
                    Some(message),
                ));
            }
            let verdict_key = match verdict {
                TrialVerdict::Improved => keys::MUSIC_TRIAL_VERDICT_IMPROVED,
                TrialVerdict::NoChange => keys::MUSIC_TRIAL_VERDICT_NO_CHANGE,
                TrialVerdict::Worse => keys::MUSIC_TRIAL_VERDICT_WORSE,
            };
            let fmt_rate = |v: f32| format!("{v:.1}");
            let fmt_jitter = |us: u64| format!("{:.2} ms", us as f64 / 1000.0);
            let before_late = fmt_rate(before.late_per_min());
            let before_under = fmt_rate(before.underflow_per_min());
            let before_jitter = fmt_jitter(before.max_jitter_us);
            let after_late = fmt_rate(after.late_per_min());
            let after_under = fmt_rate(after.underflow_per_min());
            let after_jitter = fmt_jitter(after.max_jitter_us);

            let keep_btn = Button::new("music-trial-keep")
                .label(core(lang, keys::MUSIC_TRIAL_KEEP))
                .icon(IconName::Check)
                .small();
            let keep_btn = if *verdict == TrialVerdict::Improved {
                keep_btn.primary()
            } else {
                keep_btn.outline()
            };
            let rollback_btn = Button::new("music-trial-rollback")
                .label(core(lang, keys::MUSIC_TRIAL_ROLLBACK))
                .small();
            let rollback_btn = if *verdict == TrialVerdict::Worse {
                rollback_btn.primary()
            } else {
                rollback_btn.outline()
            };

            let mut actions = div()
                .flex()
                .flex_wrap()
                .gap_1p5()
                .child(keep_btn.on_click({
                    let on_trial = on_trial.clone();
                    move |_, window, cx| on_trial(TrialAction::Keep, window, cx)
                }))
                .child(rollback_btn.on_click({
                    let on_trial = on_trial.clone();
                    move |_, window, cx| on_trial(TrialAction::Rollback, window, cx)
                }));
            let isolates = *verdict != TrialVerdict::Improved && panel.can_isolate_vst;
            if isolates {
                actions = actions.child(
                    Button::new("music-trial-isolate-after")
                        .label(core(lang, keys::MUSIC_TRIAL_ISOLATE_VST))
                        .outline()
                        .small()
                        .disabled(isolate_blocked.is_some())
                        .on_click(move |_, window, cx| {
                            on_trial(TrialAction::IsolateVst, window, cx)
                        }),
                );
            }

            box_el = box_el
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(core(lang, verdict_key)),
                )
                .child(note(core_with(
                    lang,
                    keys::MUSIC_TRIAL_BEFORE_ROW,
                    &[
                        ("buffer", &before.buffer_size),
                        ("late", &before_late),
                        ("underflow", &before_under),
                        ("jitter", &before_jitter),
                    ],
                )))
                .child(note(core_with(
                    lang,
                    keys::MUSIC_TRIAL_AFTER_ROW,
                    &[
                        ("buffer", &after.buffer_size),
                        ("late", &after_late),
                        ("underflow", &after_under),
                        ("jitter", &after_jitter),
                    ],
                )))
                .child(actions)
                .children(isolate_blocked.filter(|_| isolates).map(note));
        }
        TrialPhase::Committing { .. } => {
            box_el = box_el.child(note(core(lang, keys::MUSIC_TRIAL_COMMITTING)));
        }
        TrialPhase::RollingBack { .. } => {
            box_el = box_el.child(note(core(lang, keys::MUSIC_TRIAL_ROLLING_BACK)));
        }
        TrialPhase::RollbackFailed { message, .. } => {
            box_el = box_el
                .child(crate::part::failed(
                    "music-trial-rollback-failed",
                    lang,
                    core(lang, keys::MUSIC_TRIAL_ROLLBACK_FAILED),
                    Some(message),
                ))
                .child(
                    div().flex().flex_wrap().gap_1p5().child(
                        Button::new("music-trial-retry-rollback")
                            .label(core(lang, keys::MUSIC_TRIAL_ROLLBACK))
                            .primary()
                            .small()
                            .on_click(move |_, window, cx| {
                                on_trial(TrialAction::Rollback, window, cx)
                            }),
                    ),
                );
        }
        TrialPhase::StartFailed { message } => {
            let cause = StartFailure::of(message);
            box_el = box_el
                .child(crate::part::failed(
                    "music-trial-failed",
                    lang,
                    core(lang, keys::MUSIC_TRIAL_FAILED),
                    Some(message),
                ))
                // 見分けられた原因だけ、直し方を添える。
                .when(cause != StartFailure::Other, |this| {
                    this.child(note(core(lang, crate::view::start_failure(cause))))
                })
                .child(
                    div().flex().flex_wrap().gap_1p5().child(
                        Button::new("music-trial-failed-dismiss")
                            .label(core(lang, keys::MUSIC_TRIAL_DISMISS))
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| {
                                on_trial(TrialAction::Dismiss, window, cx)
                            }),
                    ),
                );
        }
    }

    card(core(lang, keys::MUSIC_TRIAL_TITLE), div(), box_el)
        .icon(IconName::AudioWaveform)
        .fold(fold, attention)
}

/// 試すボタンの横に出す1行：押すと起きること、または試せない理由。
fn trial_note(lang: Lang, start: &Result<u32, TrialBlocker>) -> String {
    let key = match start {
        Ok(_) => keys::MUSIC_CUTS_OUT,
        Err(TrialBlocker::DriverFixed { current }) => {
            return core_with(
                lang,
                keys::MUSIC_TRIAL_DRIVER_PANEL_HINT,
                &[("current", current)],
            )
        }
        Err(TrialBlocker::NoLarger) => keys::MUSIC_TRIAL_NO_LARGER,
        Err(TrialBlocker::Busy) => keys::MUSIC_REASON_BUSY,
        Err(TrialBlocker::Locked) => keys::REASON_LOCKED,
        Err(TrialBlocker::Verifying) => keys::MUSIC_TRIAL_VERIFYING,
    };
    core(lang, key).to_owned()
}

/// 配信ミックスの診断。診断と一緒に読む（「読み直す」で両方）。読めない項目は「-」。
/// 問い合わせ向けの細かい数なので、普段は畳む（`fold`）。
pub fn mix_diagnostics(lang: Lang, mix: &diagnostics::Mix, fold: &Fold) -> impl IntoElement {
    fn text(value: Option<impl ToString>) -> String {
        value.map_or_else(|| "-".to_owned(), |v| v.to_string())
    }
    let on_off = |v: Option<bool>| text(v.map(|on| if on { "ON" } else { "OFF" }));
    let rows = [
        (
            keys::MIX_DIAG_CAPTURE,
            text(mix.captured.map(|(all, heard)| format!("{all} / {heard}"))),
        ),
        (keys::MIX_DIAG_QUEUE, text(mix.queued)),
        (keys::MIX_DIAG_CORRECTION, text(mix.correction_ppm)),
        (keys::MIX_DIAG_DISCONTINUITIES, text(mix.discontinuities)),
        (keys::MIX_DIAG_TIMESTAMPS, text(mix.timestamp_errors)),
        (keys::MIX_DIAG_NONFINITE, text(mix.nonfinite)),
        (keys::MIX_DIAG_DISCARDED, text(mix.discarded)),
        (keys::MIX_DIAG_PRIMARY_QUEUE, text(mix.primary_queued)),
        (
            keys::MIX_DIAG_PRIMARY_CORRECTION,
            text(mix.primary_correction_ppm),
        ),
        (keys::MIX_DIAG_UNDERRUNS, text(mix.underruns)),
        (keys::MIX_DIAG_VOICE_FRAMES, text(mix.voice_frames)),
        (keys::MIX_DIAG_ATTACHED, on_off(mix.attached)),
        (keys::MIX_DIAG_READY, on_off(mix.ready)),
        (keys::MIX_DIAG_FAILED, on_off(mix.failed)),
        (keys::MIX_DIAG_PACKETS, text(mix.packets)),
        (keys::MIX_DIAG_RATE, text(mix.sample_rate)),
        (keys::MIX_DIAG_TRANSPORT, text(mix.transport_frames)),
        (keys::MIX_DIAG_DECLARED, text(mix.declared_frames)),
    ];
    card(
        core(lang, keys::MIX_DIAG_TITLE),
        div(),
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(rows.map(|(name, value)| row(lang, name, value))),
    )
    .icon(IconName::SlidersHorizontal)
    // 取り込みが失敗しているときは畳まない（畳んだ中に隠れると気づけない）。
    .fold(fold, mix.failed == Some(true))
}

/// 読み込みを止めた VST のリセット。`cleared` は直前の結果（失敗なら理由）。
/// 音楽鑑賞では「プラグイン管理」がタブの名前なので、カードは中身の名前にする。
pub fn plugins(
    lang: Lang,
    music: bool,
    cleared: Option<&Result<(), String>>,
    send: OnCommand,
) -> impl IntoElement {
    let title = if music {
        keys::EXCL_TITLE
    } else {
        keys::PLUGINS_TITLE
    };
    let lead = core_with(
        lang,
        keys::EXCL_LEAD,
        &[
            ("failed", &core(lang, keys::VST_FAILED_TITLE)),
            ("retry", &core(lang, keys::WORKSPACE_RETRY)),
        ],
    );
    card(
        core(lang, title),
        div(),
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(!music, |this| {
                this.child(
                    with_hint(
                        "exclusions-hint",
                        lang,
                        lead.clone(),
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(core(lang, keys::EXCL_TITLE)),
                    )
                    .text_sm(),
                )
            })
            .child(
                div().flex().child(
                    Button::new("exclusions-clear")
                        .label(core(lang, keys::RESET_SHORT))
                        .accessibility_label(core(lang, keys::EXCL_BUTTON))
                        .danger()
                        .outline()
                        .on_click(move |_, window, cx| {
                            let send = send.clone();
                            window.open_alert_dialog(cx, move |alert, _, _| {
                                let send = send.clone();
                                alert
                                    .title(core(lang, keys::EXCL_CONFIRM_TITLE))
                                    .description(core(lang, keys::EXCL_CONFIRM_TEXT))
                                    .ok_text(core(lang, keys::EXCL_CONFIRM))
                                    .ok_variant(ButtonVariant::Danger)
                                    .cancel_text(core(lang, keys::CANCEL))
                                    .show_cancel(true)
                                    .on_ok(move |_, _, cx| {
                                        send(Command::ClearExclusions, cx);
                                        true
                                    })
                            });
                        }),
                ),
            )
            .when_some(cleared, |this, done| match done {
                Ok(()) => this.child(note(core(lang, keys::EXCL_DONE))),
                Err(raw) => this.child(crate::part::failed(
                    "exclusions-failed",
                    lang,
                    core(lang, keys::EXCL_FAILED),
                    Some(raw),
                )),
            }),
    )
    .icon(IconName::Puzzle)
    .when(music, |card| card.hint(lang, lead))
}

/// 統計の1行：名前と値。
fn row(lang: Lang, name: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .gap_3()
        .text_sm()
        .child(div().text_color(color::muted()).child(core(lang, name)))
        .child(div().min_w_0().child(value))
}

/// はじめの設定の手順（`user-docs` の原稿から作る。アプリ側に別の説明を書かない）。日英 × 声・音楽。
static FIRST_STEPS: LazyLock<[[Vec<String>; 2]; 2]> = LazyLock::new(|| {
    [
        include_str!("../../user-docs/ja/setup.md"),
        include_str!("../../user-docs/en/setup.md"),
    ]
    .map(|source| [false, true].map(|music| docs::first_steps(source, music)))
});

/// はじめの設定：使い道に合う番号付きの手順。
pub fn first_steps(lang: Lang, music: bool) -> impl IntoElement {
    let steps = &FIRST_STEPS[usize::from(lang == Lang::En)][usize::from(music)];
    let title = core(lang, keys::HELP_START);
    card(
        title,
        doc_link(
            "help-start".to_owned(),
            core(lang, keys::HELP_MORE),
            Some(title),
            docs::SETUP,
            lang,
        ),
        div()
            .id("help-steps")
            .role(Role::List)
            .aria_label(title)
            .flex()
            .flex_col()
            .gap_2()
            .children(steps.iter().enumerate().map(|(i, step)| {
                let text = format!("{}. {step}", i + 1);
                div()
                    .id(("help-step", i))
                    .role(Role::ListItem)
                    .aria_label(text.clone())
                    .text_sm()
                    .child(text)
            })),
    )
    .icon(IconName::ListChecks)
}

/// 困ったとき：症状ごとに次の1手と、ドキュメントの該当箇所へのリンク。
/// `tray` は通知領域のアイコンがあるか。
pub fn trouble(lang: Lang, music: bool, tray: bool) -> impl IntoElement {
    card(
        core(lang, keys::HELP_TROUBLE),
        web_link(
            "help-docs",
            lang,
            core(lang, keys::HELP_DOCS),
            None,
            docs::INDEX,
        )
        .outline(),
        div().flex().flex_col().gap_3().children(
            Trouble::ALL
                .into_iter()
                .filter(move |t| t.applies(music, tray))
                .map(|trouble| {
                    let (title, body) = trouble_text(lang, trouble, music);
                    let target = trouble.target();
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                        .child(note(body))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_3()
                                .child(doc_link(
                                    format!("help-{trouble:?}"),
                                    core(lang, keys::HELP_MORE),
                                    Some(title),
                                    target,
                                    lang,
                                ))
                                .when(trouble == Trouble::NotReceived, |this| {
                                    this.children(Guide::ALL.map(|guide| {
                                        doc_link(
                                            format!("help-{guide:?}"),
                                            core(lang, guide_label(guide)),
                                            None,
                                            guide.target(),
                                            lang,
                                        )
                                    }))
                                }),
                        )
                }),
        ),
    )
    .icon(IconName::LifeBuoy)
}

/// 公式サイトのドキュメントを開くリンク。
fn doc_link(
    id: String,
    label: &'static str,
    about: Option<&str>,
    target: &'static str,
    lang: Lang,
) -> Button {
    web_link(SharedString::from(id), lang, label, about, target).link()
}

/// 押すとブラウザで公式サイトを開くボタン。アプリの外へ出ることを、押す前に印・ツールチップ・読み上げで伝える。
/// `about` は、同じ `label`（「詳しく」）が並ぶときに、読み上げで行き先を見分ける名前。
fn web_link(
    id: impl Into<ElementId>,
    lang: Lang,
    label: &'static str,
    about: Option<&str>,
    target: impl Into<SharedString>,
) -> Button {
    let target = target.into();
    let opens = core(lang, keys::HELP_OPENS_BROWSER);
    // ツールチップは読み上げの説明にもなるので、名前にはブラウザのことを重ねない。
    let name = about.map_or_else(|| label.to_owned(), |about| format!("{label} {about}"));
    Button::new(id)
        .label(label)
        .icon(IconName::ExternalLink)
        .tooltip(opens)
        .accessibility_label(name)
        .on_click(move |_, _, cx| cx.open_url(&docs::url(&target, lang == Lang::En)))
}

fn guide_label(guide: Guide) -> &'static str {
    match guide {
        Guide::Obs => keys::GUIDE_OBS,
        Guide::Call => keys::GUIDE_CALL,
    }
}

fn trouble_text(lang: Lang, trouble: Trouble, music: bool) -> (&'static str, String) {
    match trouble {
        Trouble::Silent => (
            core(lang, keys::HELP_SILENT),
            core_with(
                lang,
                keys::HELP_SILENT_BODY,
                &[
                    ("emergency", &core(lang, keys::EMERGENCY)),
                    ("gain", &core(lang, keys::OUTPUT_VOLUME)),
                ],
            ),
        ),
        Trouble::NotReceived => (
            core(lang, keys::HELP_RECEIVER),
            core(lang, keys::HELP_RECEIVER_BODY).to_owned(),
        ),
        Trouble::Dropouts => (
            core(lang, keys::HELP_DROPOUTS),
            core_with(
                lang,
                if music {
                    keys::MUSIC_HELP_DROPOUTS_BODY
                } else {
                    keys::HELP_DROPOUTS_BODY
                },
                &[
                    ("diagnostics", &core(lang, keys::DIAG_TITLE)),
                    ("trial", &core(lang, keys::MUSIC_TRIAL_TITLE)),
                ],
            ),
        ),
        Trouble::KeepsRunning => (
            core(lang, keys::HELP_KEEPS_RUNNING),
            core_with(
                lang,
                keys::HELP_KEEPS_RUNNING_BODY,
                &[
                    ("stop", &core(lang, keys::STOP_SHORT)),
                    ("quit", &core(lang, keys::TRAY_QUIT)),
                ],
            ),
        ),
    }
}

/// 用語集（`user-docs` の原稿から作る。アプリ側に別の説明を書かない）。
static GLOSSARY: LazyLock<[Vec<Term>; 2]> = LazyLock::new(|| {
    [
        docs::glossary(include_str!("../../user-docs/ja/glossary.md")),
        docs::glossary(include_str!("../../user-docs/en/glossary.md")),
    ]
});

/// 言葉の意味：各用語の短い説明と、ドキュメントの該当箇所へのリンク。
/// `fold` が `Some`（音楽鑑賞）のときは音楽に関係する用語だけにし、普段は畳む。
pub fn glossary(lang: Lang, fold: Option<&Fold>) -> impl IntoElement {
    let english = lang == Lang::En;
    let music = fold.is_some();
    let terms = GLOSSARY[usize::from(english)]
        .iter()
        .filter(move |term| term.applies(music));
    card(
        core(lang, keys::HELP_TERMS),
        div(),
        div().flex().flex_col().gap_3().children(terms.map(|term| {
            let target = format!("glossary#{}", term.anchor);
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(term.title.clone()),
                )
                .child(note(term.summary.clone()))
                .child(
                    div().flex().child(
                        web_link(
                            SharedString::from(term.anchor.clone()),
                            lang,
                            core(lang, keys::HELP_MORE),
                            Some(&term.title),
                            target,
                        )
                        .link(),
                    ),
                )
        })),
    )
    .icon(IconName::BookOpen)
    .when_some(fold, |card, fold| card.fold(fold, false))
}

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性まで持ち込むので、使う物だけを入れる。
    use super::label;
    use crate::i18n::{core, Lang};
    use crate::{part, shell, typeface, view, MIN_WINDOW_WIDTH};
    use auralyn_ui_model::settings::Section;
    use gpui_kit::{px, FontWeight};

    /// タブの字の大きさ（`Button` の Medium の `text_sm`、rem は 16px）と、左右の余白（`px_2p5`）・枠線。
    const TAB_TEXT: f32 = 14.;
    const TAB_EDGES: f32 = 2. * (10. + 1.);

    /// お知らせは面の下をマウスで押させないので、タブに重なると閉じるまで切り替えられない。
    #[test]
    fn the_notice_leaves_the_listening_settings_tabs_clickable() {
        for page in [600., 1200.].map(px) {
            let inset = part::page_inset(page);
            let tabs_bottom = inset + px(part::SEGMENT_HEIGHT);
            assert!(view::notice_top(inset, true) > tabs_bottom);
            assert!(view::notice_top(inset, false) < inset);
        }
    }

    /// タブは折り返さないので、最小の窓のページの幅に1行で収まらないと切れる。
    #[test]
    fn listening_settings_tabs_fit_one_row_at_the_min_window() {
        let page = px(MIN_WINDOW_WIDTH - shell::RAIL_WIDTH - view::SAFETY_COLUMN_WIDTH);
        let row = (page - part::page_inset(page) * 2.).as_f32();
        for lang in [Lang::Ja, Lang::En] {
            let needed: f32 = Section::MUSIC_TABS
                .map(|tab| {
                    typeface::width(core(lang, label(tab)), TAB_TEXT, FontWeight::BOLD) + TAB_EDGES
                })
                .iter()
                .sum();
            assert!(
                needed <= row,
                "{lang:?} の設定のタブは {needed:.1}px 要り、最小の窓の {row:.1}px に収まりません"
            );
        }
    }
}

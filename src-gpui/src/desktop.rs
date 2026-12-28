//! トレイとグローバルショートカット。GPUI には無いので、crate（tray-icon・global-hotkey）を
//! GPUI の主スレッドで作る。Windows の主スレッドのメッセージループを GPUI と共有できるかを確かめる。
//! 窓の × ではトレイへ隠す（音は止めない）。GPUI に窓を隠す手段が無いので、Win32 の ShowWindow を使う。

use std::path::{Path, PathBuf};

use auralyn_ui_model::connect::Purpose;
use auralyn_ui_model::shortcuts::{self, Binding};

use crate::i18n::Lang;

pub enum Action {
    Shortcut(shortcuts::Action),
    Show,
    Quit,
}

/// 保存したショートカット1つと、登録できなかった理由。
pub struct Registered {
    pub binding: Binding,
    pub error: Option<String>,
}

/// `shortcuts.json` を読む。無ければ既定。
/// `key` はキーを読む（[`shortcuts::check`]）。余分な項目がある組は読めないものとする。
fn load<K: PartialEq>(
    config_dir: &Path,
    key: impl Fn(&str) -> Option<K>,
) -> Result<Vec<Binding>, String> {
    let bytes = match std::fs::read(config_dir.join("shortcuts.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(shortcuts::defaults()),
        Err(e) => return Err(e.to_string()),
    };
    let entries: Vec<serde_json::Map<String, serde_json::Value>> =
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let pairs = entries
        .iter()
        .map(|entry| {
            let field = |name| entry.get(name).and_then(|v| v.as_str()).map(str::to_owned);
            field("action")
                .zip(field("shortcut"))
                .filter(|_| entry.len() == 2)
                .ok_or_else(|| serde_json::Value::Object(entry.clone()).to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    // 以前の版の歌・雑談へのキーは、その役目のプリセットへのキーにして保存し直す。
    // 歌・雑談をまだプリセットへ移していなければ（初めての起動でエンジンが移す前）、移すときの名前で読み、保存はしない。
    // 役目のプリセットの名前は声の側にある。声の側をまだ用意していなければ、旧版の共通の記録を読む。
    // 並びの記録が壊れているときは既定値で上書きせず、未変換の歌・雑談キーを消して保存しない。
    let voice_dir = crate::workspace::dir(config_dir, Purpose::Voice);
    let order = match crate::preset_file::load_strict(&voice_dir) {
        Ok(Some(order)) => Some(order),
        Ok(None) => crate::preset_file::load_strict(config_dir).ok().flatten(),
        Err(_) => None,
    };
    let (singing, talk) = match &order {
        Some(order) => (order.singing.as_deref(), order.talk.as_deref()),
        None => (Some("歌"), Some("雑談")),
    };
    let (pairs, changed) = shortcuts::upgrade(pairs, singing, talk);
    let bindings = shortcuts::check(pairs, key).map_err(|issue| issue.detail())?;
    if changed && order.is_some() {
        save(config_dir, &bindings, false)?;
    }
    Ok(bindings)
}

/// `shortcuts.json` へ書く（設定の画面で替えたとき）。`unreadable` は読めなかったファイルで、上書きの前に `.bak` へ写す。
fn save(config_dir: &Path, bindings: &[Binding], unreadable: bool) -> Result<(), String> {
    let path = config_dir.join("shortcuts.json");
    if unreadable && path.exists() {
        std::fs::copy(&path, path.with_extension("json.bak")).map_err(|e| e.to_string())?;
    }
    let entries: Vec<_> = bindings
        .iter()
        .map(|b| serde_json::json!({ "action": b.action.name(), "shortcut": b.shortcut }))
        .collect();
    let text = serde_json::to_vec_pretty(&entries).map_err(|e| e.to_string())?;
    crate::store::write_atomic(&path, &text).map_err(|e| e.to_string())
}

/// 二重起動を見分ける名前。設定のフォルダごとに1つ（`--config-dir` を変えた開発用の起動は別に動ける）。
/// Windows のパスは大文字と小文字を区別しないので、小文字にそろえてから数にする（FNV-1a）。
#[cfg(any(windows, test))]
fn instance_name(config_dir: &Path) -> String {
    let path = config_dir.to_string_lossy().to_lowercase();
    let hash = path
        .trim_end_matches(['\\', '/'])
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("Local\\Auralyn-{hash:016x}")
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::i18n::{core, keys};
    use global_hotkey::hotkey::HotKey;
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::OnceLock;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, IsIconic, ShowWindow, ASFW_ANY, SW_HIDE, SW_SHOW,
    };

    /// 先に起動した側が持つ「窓を前に出して」の合図（自動で戻るイベント）。あとから起動した側が立てる。
    static SHOW_SIGNAL: OnceLock<usize> = OnceLock::new();

    /// この設定のフォルダで最初の Auralyn なら `true`。もう動いていれば、その窓を前に出す合図を立てて `false`。
    /// 確かめられないとき（イベントを作れない）は起動を止めない。
    pub fn claim(config_dir: &Path) -> bool {
        let name: Vec<u16> = super::instance_name(config_dir)
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: `name` は NUL で終わり、呼び出しの間生きている。属性は既定（null）で、自動で戻る・最初は立てない。
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if handle.is_null() {
            log::warn!("二重起動を確かめられません");
            return true;
        }
        // SAFETY: 直前の CreateEventW の結果を読むだけ。
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            let _ = SHOW_SIGNAL.set(handle as usize);
            return true;
        }
        // SAFETY: `handle` はいま開いた生きたイベント。先の側が窓を前に出せるよう許してから合図を立て、閉じる。
        unsafe {
            AllowSetForegroundWindow(ASFW_ANY);
            SetEvent(handle);
            CloseHandle(handle);
        }
        false
    }

    /// あとから起動した側が合図を立てたか（読むと戻る）。
    fn show_requested() -> bool {
        SHOW_SIGNAL.get().is_some_and(|&handle| {
            // SAFETY: `handle` は `claim` で開き、プロセスの終わりまで閉じないイベント。待たずに状態を読むだけ。
            unsafe { WaitForSingleObject(handle as HANDLE, 0) == WAIT_OBJECT_0 }
        })
    }

    /// build.rs で実行ファイルに入れたアイコン（GPUI も窓とタスクバーに同じ番号を使う）。
    const APP_ICON: u16 = 1;

    /// 窓を隠す（トレイへ）・出す。窓の取っ手が取れなければ何もしない。
    pub fn set_shown(window: &gpui_kit::Window, shown: bool) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: `handle` は GPUI がいま持っている生きた窓のもので、この呼び出しは GPUI と同じ主スレッドで行う。
        // ShowWindow は窓の表示の状態を変えるだけで、メモリを渡さない。
        unsafe {
            ShowWindow(
                handle.hwnd.get() as windows_sys::Win32::Foundation::HWND,
                if shown { SW_SHOW } else { SW_HIDE },
            );
        }
    }

    /// 窓を最小化しているか。取っ手が取れなければ、していないものとして扱う。
    pub fn is_minimized(window: &gpui_kit::Window) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return false;
        };
        // SAFETY: `handle` は GPUI がいま持っている生きた窓のもので、状態を読むだけ。
        unsafe { IsIconic(handle.hwnd.get() as windows_sys::Win32::Foundation::HWND) != 0 }
    }

    /// 窓のタイトルバーを暗い色にするか（テーマに合わせる）。Windows 10 の古い版などで断られても何もしない。
    pub fn set_dark_title(window: &gpui_kit::Window, dark: bool) {
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let value: windows_sys::core::BOOL = dark.into();
        // SAFETY: `handle` は GPUI がいま持っている生きた窓のもの。`value` は呼び出しの間生きていて、大きさを正しく渡す。
        unsafe {
            DwmSetWindowAttribute(
                handle.hwnd.get() as windows_sys::Win32::Foundation::HWND,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&value as *const windows_sys::core::BOOL).cast(),
                std::mem::size_of::<windows_sys::core::BOOL>() as u32,
            );
        }
    }

    pub struct Desktop {
        _tray: Option<TrayIcon>,
        show: MenuItem,
        mute: MenuItem,
        quit: MenuItem,
        /// 登録の仕組み。作れなければ、どの組も同じ理由で登録できない。
        manager: Result<GlobalHotKeyManager, String>,
        /// 登録したキーと操作。
        hotkeys: Vec<(HotKey, shortcuts::Action)>,
        /// キーの取得中は登録を外す（押したキーが窓に届くように）。
        paused: bool,
        lang: Lang,
        config_dir: PathBuf,
        pub shortcuts: Vec<Registered>,
        /// 保存を読めなかった理由。このときは1つも登録しない。
        pub shortcuts_error: Option<String>,
        pub tray_error: Option<String>,
    }

    impl Desktop {
        pub fn new(lang: Lang, config_dir: &Path) -> Self {
            let show = MenuItem::new(core(lang, keys::TRAY_SHOW), true, None);
            let mute = MenuItem::new(core(lang, keys::EMERGENCY), true, None);
            let quit = MenuItem::new(core(lang, keys::TRAY_QUIT), true, None);
            let menu = Menu::new();
            let tray = menu
                .append_items(&[&show, &mute, &quit])
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    Icon::from_resource(APP_ICON, Some((32, 32))).map_err(|e| e.to_string())
                })
                .and_then(|icon| {
                    TrayIconBuilder::new()
                        .with_menu(Box::new(menu))
                        .with_tooltip("Auralyn")
                        .with_icon(icon)
                        .build()
                        .map_err(|e| e.to_string())
                });
            let (tray, tray_error) = split(tray);
            let loaded = load(config_dir, |s| s.parse::<HotKey>().ok().map(|k| k.id()));
            let (bindings, shortcuts_error) = split(loaded);
            let mut desktop = Self {
                _tray: tray,
                show,
                mute,
                quit,
                manager: GlobalHotKeyManager::new().map_err(|e| e.to_string()),
                hotkeys: Vec::new(),
                paused: false,
                lang,
                config_dir: config_dir.to_owned(),
                shortcuts: Vec::new(),
                shortcuts_error,
                tray_error,
            };
            desktop.register(bindings.unwrap_or_default());
            desktop
        }

        /// いまの登録を外し、`bindings` を登録し直す（止めている間は覚えるだけ）。
        fn register(&mut self, bindings: Vec<Binding>) {
            if let Ok(manager) = &self.manager {
                for (hotkey, _) in self.hotkeys.drain(..) {
                    let _ = manager.unregister(hotkey);
                }
            }
            // 止めている間は、前に登録できなかった印をそのまま残す。
            let previous = std::mem::take(&mut self.shortcuts);
            self.shortcuts = bindings
                .into_iter()
                .map(|binding| {
                    let error = if self.paused {
                        previous
                            .iter()
                            .find(|r| r.binding == binding)
                            .and_then(|r| r.error.clone())
                    } else {
                        self.manager
                            .as_ref()
                            .map_err(Clone::clone)
                            .and_then(|manager| register(manager, &binding.shortcut, self.lang))
                            .map(|hotkey| self.hotkeys.push((hotkey, binding.action.clone())))
                            .err()
                    };
                    Registered { binding, error }
                })
                .collect();
        }

        /// キーの取得の間、登録を外す・戻す。
        pub fn set_paused(&mut self, paused: bool) {
            if self.paused == paused {
                return;
            }
            self.paused = paused;
            self.register(self.bindings());
        }

        /// 替えた組を保存して登録し直す。保存できなければ何も替えない。
        pub fn apply(&mut self, bindings: Vec<Binding>) -> Result<(), String> {
            save(&self.config_dir, &bindings, self.shortcuts_error.is_some())?;
            self.shortcuts_error = None;
            self.register(bindings);
            Ok(())
        }

        pub fn set_lang(&mut self, lang: Lang) {
            self.lang = lang;
            self.show.set_text(core(lang, keys::TRAY_SHOW));
            self.mute.set_text(core(lang, keys::EMERGENCY));
            self.quit.set_text(core(lang, keys::TRAY_QUIT));
        }

        /// 描画の周期で呼ぶ。届いている操作を全部返す。
        pub fn poll(&self) -> Vec<Action> {
            let mut actions = Vec::new();
            if show_requested() {
                actions.push(Action::Show);
            }
            while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
                if event.state != HotKeyState::Pressed {
                    continue;
                }
                if let Some((_, action)) = self
                    .hotkeys
                    .iter()
                    .find(|(hotkey, _)| hotkey.id() == event.id)
                {
                    actions.push(Action::Shortcut(action.clone()));
                }
            }
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == *self.show.id() {
                    actions.push(Action::Show);
                } else if event.id == *self.mute.id() {
                    actions.push(Action::Shortcut(shortcuts::Action::MuteToggle));
                } else if event.id == *self.quit.id() {
                    actions.push(Action::Quit);
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    actions.push(Action::Show);
                }
            }
            actions
        }
    }

    /// 1つ登録する。ほかのアプリが使っているときは、そう書いた理由を返す。
    fn register(
        manager: &GlobalHotKeyManager,
        shortcut: &str,
        lang: Lang,
    ) -> Result<HotKey, String> {
        let hotkey: HotKey = shortcut.parse().map_err(|e| format!("{e}"))?;
        manager.register(hotkey).map_err(|e| match e {
            global_hotkey::Error::AlreadyRegistered(_) => {
                core(lang, keys::HOTKEY_IN_USE).to_owned()
            }
            e => e.to_string(),
        })?;
        Ok(hotkey)
    }

    fn split<T>(result: Result<T, String>) -> (Option<T>, Option<String>) {
        match result {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error)),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    /// Windows 以外では作らない（対象は Windows だけ）。保存は読んで、登録できない理由を付けて見せる。
    pub struct Desktop {
        config_dir: PathBuf,
        pub shortcuts: Vec<Registered>,
        pub shortcuts_error: Option<String>,
        pub tray_error: Option<String>,
    }

    impl Desktop {
        pub fn new(_lang: Lang, config_dir: &Path) -> Self {
            let (bindings, shortcuts_error) = match load(config_dir, |s| Some(s.to_owned())) {
                Ok(bindings) => (bindings, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            Self {
                config_dir: config_dir.to_owned(),
                shortcuts: unregistered(bindings),
                shortcuts_error,
                tray_error: Some("Windows only".into()),
            }
        }

        pub fn set_paused(&mut self, _paused: bool) {}

        pub fn apply(&mut self, bindings: Vec<Binding>) -> Result<(), String> {
            save(&self.config_dir, &bindings, self.shortcuts_error.is_some())?;
            self.shortcuts_error = None;
            self.shortcuts = unregistered(bindings);
            Ok(())
        }

        pub fn set_lang(&mut self, _lang: Lang) {}

        pub fn poll(&self) -> Vec<Action> {
            Vec::new()
        }
    }

    fn unregistered(bindings: Vec<Binding>) -> Vec<Registered> {
        bindings
            .into_iter()
            .map(|binding| Registered {
                binding,
                error: Some("Windows only".into()),
            })
            .collect()
    }

    pub fn set_shown(_window: &gpui_kit::Window, _shown: bool) {}

    pub fn claim(_config_dir: &Path) -> bool {
        true
    }

    pub fn is_minimized(_window: &gpui_kit::Window) -> bool {
        false
    }

    pub fn set_dark_title(_window: &gpui_kit::Window, _dark: bool) {}
}

pub use imp::{claim, is_minimized, set_dark_title, set_shown, Desktop};

impl Desktop {
    /// いまの組（登録できたかによらない）。
    pub fn bindings(&self) -> Vec<Binding> {
        self.shortcuts.iter().map(|s| s.binding.clone()).collect()
    }

    /// 登録できなかったショートカットがあるか。
    pub fn shortcut_failed(&self) -> bool {
        self.shortcuts.iter().any(|s| s.error.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_name_ignores_case_and_trailing_separator_but_not_folder() {
        let name = |path: &str| instance_name(Path::new(path));
        assert_eq!(name(r"C:\Users\A\AppData"), name(r"c:\users\a\appdata\"));
        assert_ne!(name(r"C:\Users\A\AppData"), name(r"C:\Users\A\Other"));
        assert!(name(r"C:\x").starts_with(r"Local\Auralyn-"));
    }

    #[test]
    fn old_mode_shortcuts_become_the_renamed_voice_presets() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("auralyn-desktop-{}-{stamp}", std::process::id()));
        let voice = crate::workspace::dir(&root, Purpose::Voice);
        std::fs::create_dir_all(&voice).unwrap();
        // 旧版の共通の記録には古い名前が残るので、声の側を先に読む。
        for (dir, singing) in [(&root, "歌"), (&voice, "歌モード")] {
            let order = auralyn_ui_model::profile::Order {
                names: vec![singing.into()],
                singing: Some(singing.into()),
                talk: None,
            };
            crate::preset_file::save(dir, &order).unwrap();
        }
        std::fs::write(
            root.join("shortcuts.json"),
            r#"[{"action":"singingOn","shortcut":"Alt+KeyS"}]"#,
        )
        .unwrap();
        let bindings = load(&root, |s| Some(s.to_owned())).unwrap();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].action.name(), "preset:歌モード");
        let saved = std::fs::read_to_string(root.join("shortcuts.json")).unwrap();
        assert!(saved.contains("preset:歌モード"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_voice_preset_order_does_not_overwrite_legacy_mode_shortcuts() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "auralyn-desktop-corrupt-{}-{stamp}",
            std::process::id()
        ));
        let voice = crate::workspace::dir(&root, Purpose::Voice);
        std::fs::create_dir_all(&voice).unwrap();
        std::fs::write(voice.join("gpui_presets.json"), "{").unwrap();
        let raw = r#"[{"action":"singingOn","shortcut":"Alt+KeyS"}]"#;
        std::fs::write(root.join("shortcuts.json"), raw).unwrap();
        let bindings = load(&root, |s| Some(s.to_owned())).unwrap();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].action.name(), "preset:歌");
        // 元のファイルは未変換のまま残る。
        assert_eq!(
            std::fs::read_to_string(root.join("shortcuts.json")).unwrap(),
            raw
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

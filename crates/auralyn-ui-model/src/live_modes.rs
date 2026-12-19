//! プリセットの切り替えの様子（エンジンの「本番モード」の状態）と、上の帯の札。
//! `Mode`（歌・雑談）は、以前の版から移した役目（`profile::Order`）と OBS の古い保存を読むためだけに残す。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Singing,
    Talk,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Singing, Mode::Talk];
}

/// 切り替えの途中経過（ホストの `transaction`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    /// `failed`・`recovery_required` なら止まっている。それ以外は進行中。
    pub phase: String,
    pub recovery_available: bool,
    pub error: Option<String>,
}

impl Transaction {
    /// 進行中で、待つしかない。
    pub fn busy(&self) -> bool {
        !matches!(self.phase.as_str(), "failed" | "recovery_required")
    }

    /// 新しい切り替え・保存を断る。
    pub fn blocks_changes(&self) -> bool {
        self.phase != "failed" || self.recovery_available
    }
}

/// 画面に出す状態。
#[derive(Debug, Clone, PartialEq)]
pub struct LiveModes {
    pub running: bool,
    /// エンジンがかけた（かけている・切り替え中なら切り替え先の）プリセットの名前。手で変えたら消える。
    pub preset: Option<String>,
    /// ホストの `phase`：`custom`（手で変えた）・`stopped`・`queued`・`transitioning`・`settled`・`partial`。
    pub phase: String,
    /// 本番保護（ON の間は VST の変更などをホストが断る）。
    pub armed: bool,
    pub transaction: Option<Transaction>,
    pub error: Option<String>,
}

impl LiveModes {
    fn blocked(&self) -> bool {
        self.transaction
            .as_ref()
            .is_some_and(Transaction::blocks_changes)
    }

    /// プリセットを切り替えられる（途中の切り替え・復旧待ちが無い）。止まっていても切り替えられる。
    pub fn can_switch(&self) -> bool {
        !self.blocked()
    }

    /// 本番保護を切り替えられる。外すのはいつでもできる（ホストも外すことだけは断らない）。
    pub fn can_protect(&self) -> bool {
        self.armed || (self.running && !self.blocked())
    }

    /// 復旧のボタンを出す。
    pub fn recoverable(&self) -> bool {
        self.transaction
            .as_ref()
            .is_some_and(|t| t.recovery_available && !t.busy())
    }

    /// かかって見えるプリセット。かけ終わったときだけ。
    pub fn current_preset(&self) -> Option<&str> {
        self.preset.as_deref().filter(|_| self.phase == "settled")
    }

    /// 切り替え中。
    pub fn switching(&self) -> bool {
        matches!(self.phase.as_str(), "queued" | "transitioning")
            || self.transaction.as_ref().is_some_and(Transaction::busy)
    }

    /// 定期的に読み直すか（プリセットがかかっているか、切り替えの途中）。
    pub fn polls(&self) -> bool {
        self.preset.is_some() || self.switching() || self.transaction.is_some()
    }
}

/// 上の帯のプリセットの札。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chip {
    /// プリセットが1つも無い。押すと音づくりのプリセットを開く。
    Add,
    /// かかっているプリセットが無い（手で変えたあと・まだ選んでいない）。押すと一覧。
    Choose,
    /// かかっているプリセット。止まっている間は薄く出す（開始するとかかる）。
    Current { name: String, stopped: bool },
    /// 切り替え中。
    Switching(Option<String>),
    /// 切り替えに失敗して復旧が要る。押すと音づくりのプリセットを開く。
    Failed,
}

/// 帯の札を決める。`presets` は一覧に出るプリセットの数。状態をまだ読めていなければ、数だけで決める。
pub fn chip(modes: Option<&LiveModes>, presets: usize) -> Chip {
    let Some(modes) = modes else {
        return if presets == 0 {
            Chip::Add
        } else {
            Chip::Choose
        };
    };
    if modes.recoverable()
        || modes
            .transaction
            .as_ref()
            .is_some_and(|t| t.phase == "recovery_required")
    {
        return Chip::Failed;
    }
    if modes.switching() {
        return Chip::Switching(modes.preset.clone());
    }
    if presets == 0 {
        return Chip::Add;
    }
    // 「直前に戻す」でかけた退避は一覧に無い内部の名前なので、札には出さない。
    let preset = modes
        .preset
        .as_ref()
        .filter(|name| *name != crate::profile::BACKUP_NAME);
    match (preset, modes.phase.as_str()) {
        (Some(name), "settled") => Chip::Current {
            name: name.clone(),
            stopped: false,
        },
        (Some(name), "stopped") => Chip::Current {
            name: name.clone(),
            stopped: true,
        },
        _ => Chip::Choose,
    }
}

/// 読み直したら音づくりも読み直すか：切り替えが終わって別のプリセットがかかったとき。
/// 手で変えて「いまの調整」になったとき（かかったプリセットが無い）は、画面の値がもう新しいので読み直さない。
pub fn reload_after(before: Option<&LiveModes>, after: &LiveModes) -> bool {
    let seen = |m: &LiveModes| (m.switching(), m.current_preset().map(str::to_owned));
    let now = seen(after);
    before.is_some_and(|b| seen(b) != now) && !now.0 && now.1.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes() -> LiveModes {
        LiveModes {
            running: true,
            preset: None,
            phase: "custom".to_owned(),
            armed: false,
            transaction: None,
            error: None,
        }
    }

    fn transaction(phase: &str, recovery_available: bool) -> Option<Transaction> {
        Some(Transaction {
            phase: phase.to_owned(),
            recovery_available,
            error: None,
        })
    }

    fn settled(name: &str) -> LiveModes {
        LiveModes {
            phase: "settled".to_owned(),
            preset: Some(name.to_owned()),
            ..modes()
        }
    }

    #[test]
    fn sound_is_reread_only_when_a_switch_lands_on_a_preset() {
        let switching = LiveModes {
            phase: "transitioning".to_owned(),
            preset: Some("雑談".to_owned()),
            ..modes()
        };
        assert!(reload_after(Some(&switching), &settled("雑談")));
        assert!(reload_after(Some(&settled("歌")), &settled("雑談")));
        assert!(!reload_after(Some(&settled("雑談")), &modes()));
        assert!(!reload_after(None, &settled("雑談")));
        assert!(!reload_after(Some(&settled("雑談")), &switching));
        assert!(switching.polls() && settled("歌").polls() && !modes().polls());
    }

    #[test]
    fn a_pending_or_recoverable_transaction_blocks_switching() {
        for (phase, recovery, blocked) in [
            ("applying", false, true),
            ("failed", false, false),
            ("failed", true, true),
            ("recovery_required", true, true),
        ] {
            let live = LiveModes {
                transaction: transaction(phase, recovery),
                ..modes()
            };
            assert_eq!(!live.can_switch(), blocked, "{phase} {recovery}");
        }
    }

    #[test]
    fn recovery_shows_only_when_the_host_offers_it_and_nothing_is_running() {
        let failed = LiveModes {
            transaction: transaction("failed", true),
            ..modes()
        };
        assert!(failed.recoverable());
        let running = LiveModes {
            transaction: transaction("applying", true),
            ..modes()
        };
        assert!(!running.recoverable());
        assert!(running.switching());
    }

    #[test]
    fn a_preset_looks_current_only_once_it_has_settled() {
        assert_eq!(settled("歌").current_preset(), Some("歌"));
        let queued = LiveModes {
            phase: "queued".to_owned(),
            ..settled("歌")
        };
        assert!(queued.switching());
        assert_eq!(queued.current_preset(), None);
        assert_eq!(
            LiveModes {
                phase: "custom".to_owned(),
                ..settled("歌")
            }
            .current_preset(),
            None
        );
    }

    #[test]
    fn the_band_chip_follows_the_preset_and_the_switch() {
        assert_eq!(chip(None, 0), Chip::Add);
        assert_eq!(chip(None, 2), Chip::Choose);
        let named = |phase: &str| LiveModes {
            phase: phase.to_owned(),
            ..settled("バラード")
        };
        let current = |stopped| Chip::Current {
            name: "バラード".into(),
            stopped,
        };
        assert_eq!(chip(Some(&named("settled")), 2), current(false));
        assert_eq!(chip(Some(&named("stopped")), 2), current(true));
        assert_eq!(chip(Some(&named("custom")), 2), Chip::Choose);
        for phase in ["settled", "stopped"] {
            let restored = LiveModes {
                preset: Some(crate::profile::BACKUP_NAME.to_owned()),
                ..named(phase)
            };
            assert_eq!(chip(Some(&restored), 2), Chip::Choose);
        }
        assert_eq!(chip(Some(&named("settled")), 0), Chip::Add);
        assert_eq!(
            chip(Some(&named("transitioning")), 2),
            Chip::Switching(Some("バラード".into()))
        );
        let failed = LiveModes {
            transaction: transaction("failed", true),
            ..named("settled")
        };
        assert_eq!(chip(Some(&failed), 2), Chip::Failed);
        let settled_failure = LiveModes {
            transaction: transaction("failed", false),
            ..named("settled")
        };
        assert_eq!(chip(Some(&settled_failure), 2), current(false));
    }

    #[test]
    fn protection_can_always_be_turned_off() {
        let armed = LiveModes {
            armed: true,
            running: false,
            transaction: transaction("applying", false),
            ..modes()
        };
        assert!(armed.can_protect());
        let stopped = LiveModes {
            running: false,
            ..modes()
        };
        assert!(!stopped.can_protect());
    }
}

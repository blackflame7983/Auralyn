//! 歌・雑談モード。
//! 歌・雑談は役目を持つプリセットで、本番中にショートカットや OBS のシーンからも切り替える。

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
    /// 最後にかけたモード。
    pub applied: Option<Mode>,
    /// 切り替え先（切り替え中の表示に使う）。
    pub target: Option<Mode>,
    /// エンジンがかけた（かけている）プリセットの名前。手で変えたら消える。
    pub preset: Option<String>,
    /// ホストの `phase`：`custom`（手で変えた）・`stopped`・`queued`・`transitioning`・`settled`・`partial`。
    pub phase: String,
    /// 歌・雑談のプリセットがあるか。
    pub singing_saved: bool,
    pub talk_saved: bool,
    /// 本番保護（ON の間は VST の変更などをホストが断る）。
    pub armed: bool,
    pub transaction: Option<Transaction>,
    pub error: Option<String>,
}

impl LiveModes {
    pub fn saved(&self, mode: Mode) -> bool {
        match mode {
            Mode::Singing => self.singing_saved,
            Mode::Talk => self.talk_saved,
        }
    }

    fn blocked(&self) -> bool {
        self.transaction
            .as_ref()
            .is_some_and(Transaction::blocks_changes)
    }

    /// 切り替えられる。そのモードを保存してあり、途中の切り替えが無いとき。
    /// 止まっていても選べる（ホストが目標として持ち、開始したらかける）。
    pub fn can_select(&self, mode: Mode) -> bool {
        self.saved(mode) && !self.blocked()
    }

    /// 今の音づくりを登録できる。かかっている内蔵の処理を読むので、音声が動いているときだけ。
    pub fn can_save(&self) -> bool {
        self.running && !self.blocked()
    }

    /// 選べない理由を言葉にするモード：片方だけ未登録のとき。
    /// 両方とも未登録なら最初の案内、途中の切り替えは別の知らせが理由を出す（#999）。
    pub fn unregistered(&self) -> Option<Mode> {
        if self.blocked() {
            return None;
        }
        match (self.singing_saved, self.talk_saved) {
            (false, true) => Some(Mode::Singing),
            (true, false) => Some(Mode::Talk),
            _ => None,
        }
    }

    /// 登録できないのは音声が止まっているからか（途中の切り替えは別の知らせが理由を出す）。
    pub fn save_needs_audio(&self) -> bool {
        !self.running && !self.blocked()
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

    /// 選ばれて見えるモード。かけ終わったときだけで、手で変えた後や途中はどちらも選ばない。
    pub fn selected(&self) -> Option<Mode> {
        self.applied.filter(|_| self.phase == "settled")
    }

    /// 切り替え中。
    pub fn switching(&self) -> bool {
        matches!(self.phase.as_str(), "queued" | "transitioning")
            || self.transaction.as_ref().is_some_and(Transaction::busy)
    }

    /// 定期的に読み直すか（登録があるか、切り替えの途中）。
    pub fn polls(&self) -> bool {
        self.singing_saved || self.talk_saved || self.switching() || self.transaction.is_some()
    }

    /// 上の帯に出すモード。切り替え中なら切り替え先（`true`）、終わっていればかかっているモード。
    pub fn shown_mode(&self) -> Option<(Mode, bool)> {
        if self.switching() {
            self.target.map(|mode| (mode, true))
        } else {
            self.selected().map(|mode| (mode, false))
        }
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
    match (&modes.preset, modes.phase.as_str()) {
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

/// 読み直したら音づくりも読み直すか：切り替えが終わって別のモードがかかったとき。
/// 手で変えて「いまの調整」になったとき（かかったモードが無い）は、画面の値がもう新しいので読み直さない。
pub fn reload_after(before: Option<&LiveModes>, after: &LiveModes) -> bool {
    let seen = |m: &LiveModes| (m.switching(), m.selected());
    let now = seen(after);
    before.is_some_and(|b| seen(b) != now) && !now.0 && now.1.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes() -> LiveModes {
        LiveModes {
            running: true,
            applied: Some(Mode::Singing),
            target: Some(Mode::Singing),
            preset: None,
            phase: "custom".to_owned(),
            singing_saved: true,
            talk_saved: false,
            armed: false,
            transaction: None,
            error: None,
        }
    }

    #[test]
    fn reasons_are_given_only_when_nothing_else_explains_them() {
        let busy = Some(Transaction {
            phase: "applying".to_owned(),
            recovery_available: false,
            error: None,
        });
        assert_eq!(modes().unregistered(), Some(Mode::Talk));
        let both = LiveModes {
            talk_saved: true,
            ..modes()
        };
        assert_eq!(both.unregistered(), None);
        let none = LiveModes {
            singing_saved: false,
            ..modes()
        };
        assert_eq!(none.unregistered(), None);
        let switching = LiveModes {
            transaction: busy.clone(),
            ..modes()
        };
        assert_eq!(switching.unregistered(), None);

        assert!(!modes().save_needs_audio());
        let stopped = LiveModes {
            running: false,
            ..modes()
        };
        assert!(stopped.save_needs_audio());
        assert!(!LiveModes {
            transaction: busy,
            ..stopped
        }
        .save_needs_audio());
    }

    #[test]
    fn sound_is_reread_only_when_a_switch_lands_on_a_mode() {
        let settled = |mode| LiveModes {
            phase: "settled".to_owned(),
            applied: Some(mode),
            ..modes()
        };
        let switching = LiveModes {
            phase: "transitioning".to_owned(),
            target: Some(Mode::Talk),
            ..modes()
        };
        assert!(reload_after(Some(&switching), &settled(Mode::Talk)));
        assert!(reload_after(
            Some(&settled(Mode::Singing)),
            &settled(Mode::Talk)
        ));
        assert!(!reload_after(Some(&settled(Mode::Talk)), &modes()));
        assert!(!reload_after(None, &settled(Mode::Talk)));
        assert!(!reload_after(Some(&settled(Mode::Talk)), &switching));
        assert_eq!(switching.shown_mode(), Some((Mode::Talk, true)));
        assert_eq!(
            settled(Mode::Singing).shown_mode(),
            Some((Mode::Singing, false))
        );
        assert_eq!(modes().shown_mode(), None);
        let unregistered = LiveModes {
            singing_saved: false,
            ..modes()
        };
        assert!(modes().polls() && !unregistered.polls() && LiveModes { ..switching }.polls());
    }

    fn transaction(phase: &str, recovery_available: bool) -> Option<Transaction> {
        Some(Transaction {
            phase: phase.to_owned(),
            recovery_available,
            error: None,
        })
    }

    #[test]
    fn only_saved_modes_can_be_selected_and_saving_needs_audio() {
        let live = modes();
        assert!(live.can_select(Mode::Singing));
        assert!(!live.can_select(Mode::Talk));
        let stopped = LiveModes {
            running: false,
            ..modes()
        };
        assert!(stopped.can_select(Mode::Singing));
        assert!(!stopped.can_save());
    }

    #[test]
    fn a_pending_or_recoverable_transaction_blocks_changes() {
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
            assert_eq!(
                !live.can_select(Mode::Singing),
                blocked,
                "{phase} {recovery}"
            );
            assert_eq!(!live.can_save(), blocked, "{phase} {recovery}");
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
    fn a_mode_looks_selected_only_once_it_has_settled() {
        assert_eq!(modes().selected(), None);
        let settled = LiveModes {
            phase: "settled".to_owned(),
            ..modes()
        };
        assert_eq!(settled.selected(), Some(Mode::Singing));
        let named = LiveModes {
            preset: Some("歌".to_owned()),
            ..settled
        };
        assert_eq!(named.current_preset(), Some("歌"));
        assert_eq!(
            LiveModes {
                preset: Some("歌".to_owned()),
                ..modes()
            }
            .current_preset(),
            None
        );
        let queued = LiveModes {
            phase: "queued".to_owned(),
            ..modes()
        };
        assert!(queued.switching());
    }

    #[test]
    fn the_band_chip_follows_the_preset_and_the_switch() {
        assert_eq!(chip(None, 0), Chip::Add);
        assert_eq!(chip(None, 2), Chip::Choose);
        let named = |phase: &str| LiveModes {
            phase: phase.to_owned(),
            preset: Some("バラード".to_owned()),
            ..modes()
        };
        assert_eq!(
            chip(Some(&named("settled")), 2),
            Chip::Current {
                name: "バラード".into(),
                stopped: false
            }
        );
        assert_eq!(
            chip(Some(&named("stopped")), 2),
            Chip::Current {
                name: "バラード".into(),
                stopped: true
            }
        );
        assert_eq!(chip(Some(&named("custom")), 2), Chip::Choose);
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
        assert_eq!(
            chip(Some(&settled_failure), 2),
            Chip::Current {
                name: "バラード".into(),
                stopped: false
            }
        );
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

//! 入力・出力の音量、ミュート、ピーク保護の保存と、音を始める前の反映。

use super::*;
use anyhow::Context as _;

pub(super) const LEVELS_FILE: &str = "gpui_levels.json";

/// エンジンが最後に受け付けた値。次の起動でも、音が出る前にこの値へ戻す。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// 0〜2（1 が 100%）。
    pub input: f32,
    /// 0〜2（1 が 100%）。
    pub output: f32,
    pub muted: bool,
    pub sample: PeakConfig,
    /// 設定の形と範囲は `sample` と同じ。
    pub true_peak: PeakConfig,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            input: 1.0,
            output: 1.0,
            muted: false,
            sample: PeakConfig::default(),
            true_peak: PeakConfig::default(),
        }
    }
}

impl Levels {
    /// 保存が無ければ既定。読めない・壊れている・範囲の外なら `Err`（100% で鳴らさず、上書きもしないように）。
    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(LEVELS_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("読めません: {}", path.display())),
        };
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|value| Self::from_json(&value))
            .with_context(|| format!("音量の保存が壊れています: {}", path.display()))
    }

    pub(super) fn save(&self, dir: &Path) -> anyhow::Result<()> {
        let path = dir.join(LEVELS_FILE);
        store::write_atomic(&path, self.to_json().to_string().as_bytes())
            .with_context(|| format!("保存できません: {}", path.display()))
    }

    fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "input": self.input,
            "output": self.output,
            "muted": self.muted,
            "sample": self.sample,
            "truePeak": self.true_peak,
        })
    }

    fn from_json(value: &serde_json::Value) -> Option<Self> {
        if value["version"] != 1 {
            return None;
        }
        let gain = |key: &str| {
            let gain = value[key].as_f64()? as f32;
            valid_gain(gain).then_some(gain)
        };
        let peak = |key: &str| {
            serde_json::from_value::<PeakConfig>(value[key].clone())
                .ok()?
                .validate()
                .ok()
        };
        Some(Self {
            input: gain("input")?,
            output: gain("output")?,
            muted: value["muted"].as_bool()?,
            sample: peak("sample")?,
            true_peak: peak("truePeak")?,
        })
    }

    fn limit(&self, limit: Limit) -> PeakConfig {
        match limit {
            Limit::Sample => self.sample,
            Limit::TruePeak => self.true_peak,
        }
    }

    pub(super) fn set_limit(&mut self, limit: Limit, config: PeakConfig) {
        match limit {
            Limit::Sample => self.sample = config,
            Limit::TruePeak => self.true_peak = config,
        }
    }
}

fn valid_gain(value: f32) -> bool {
    (0.0..=2.0).contains(&value)
}

/// エンジン側が安全のために掛けたミュートを、控えに取り込む。取り込んだら `true`。
/// 解除の向き（控えがミュートで、エンジン側が解除）には合わせない。
fn sync_host_mute(levels: &mut Levels, host_muted: bool) -> bool {
    let adopt = host_muted && !levels.muted;
    if adopt {
        levels.muted = true;
    }
    adopt
}

impl Control {
    /// 音を始める前に、保存した出力音量・ミュート・ピーク保護をエンジンへ渡す。失敗したら、もう一度呼べる。
    /// 子が作り直されたときは `AudioHost` が同じ値を引き継ぐ。
    pub(super) fn protect(&mut self) -> anyhow::Result<()> {
        self.protected = false;
        // このあとの送り直しで、エンジン側の安全のミュートを解除しないように、先に控えへ取り込む。
        self.adopt_host_mute();
        let levels = self.levels;
        self.host.set_start_output_gain(levels.output)?;
        // 子を起こすのはミュートの命令。ピーク保護は動いている子にしか送れないので、OFF でも先に送る。
        self.host.set_global_mute(levels.muted)?;
        self.host.set_input_gain(levels.input)?;
        for limit in Limit::ALL {
            let config = levels.limit(limit);
            let peak = self.limit(limit, Some(config))?;
            anyhow::ensure!(
                peak_config(&peak) == config,
                "保存したピーク保護を反映できません"
            );
        }
        self.protected = true;
        Ok(())
    }

    pub(super) fn change_input(&mut self, value: f32) -> anyhow::Result<()> {
        anyhow::ensure!(valid_gain(value), "入力音量は0〜200%で指定してください");
        self.host.set_input_gain(value)?;
        self.levels.input = value;
        self.levels_dirty = true;
        Ok(())
    }

    pub(super) fn change_output(&mut self, value: f32) -> anyhow::Result<()> {
        anyhow::ensure!(valid_gain(value), "出力音量は0〜200%で指定してください");
        // 受付後の反映確認だけ失敗する場合もある。下げた音量を次の開始で戻さない。
        if let Err(error) = self.host.set_output_gain(value) {
            self.output_at_start = value <= self.levels.output;
            if value < self.levels.output {
                self.host.set_start_output_gain(value)?;
                self.levels.output = value;
                self.levels_dirty = true;
            } else {
                self.host.set_start_output_gain(self.levels.output)?;
            }
            return Err(error);
        }
        self.levels.output = value;
        self.levels_dirty = true;
        Ok(())
    }

    /// 音量の変更の結果を知らせる。成功は、前に失敗していたときだけ（動かすたびに知らせない）。
    pub(super) fn volume_changed(&mut self, side: Side, result: anyhow::Result<()>) {
        let failed_before = self.unapplied.set(side, result.is_err());
        let notice = match result {
            Err(e) => Notice::VolumeFailed(side, e.to_string()),
            Ok(()) if failed_before => Notice::VolumeApplied(side),
            Ok(()) => return,
        };
        let _ = self.notices.send(notice);
    }

    /// 始め直せた。次の開始で送る値にしてあった出力音量は、もう効いている。
    pub(super) fn output_started(&mut self) {
        if self.unapplied.output() && self.output_at_start {
            self.volume_changed(Side::Output, Ok(()));
        }
    }

    /// エンジン側のミュートを控えと画面に合わせる（[`sync_host_mute`]）。
    pub(super) fn adopt_host_mute(&mut self) {
        if sync_host_mute(&mut self.levels, self.host.global_muted()) {
            self.levels_dirty = true;
            let _ = self.notices.send(Notice::Muted(true));
        }
    }

    /// 長い命令の途中に届いた緊急ミュート（[`Engine::request_urgent_mute`]）を、命令の順を待たずに効かせる。
    pub(super) fn apply_urgent_mute(&mut self) {
        if !self.urgent_mute.swap(false, Ordering::SeqCst) {
            return;
        }
        self.levels.muted = true;
        self.levels_dirty = true;
        // 落ちた子には送らない（送ると子を起こす）。同じ要求の `SetMute(true)` が順番どおりに届く。
        if !self.child_gone() {
            if let Err(e) = self.host.set_global_mute(true) {
                // 効いていないので「ミュート中」とは知らせない。結果は、このあとの `SetMute(true)` が知らせる。
                log::warn!("緊急ミュートを反映できません: {e}");
                return;
            }
        }
        let _ = self.notices.send(Notice::Muted(true));
    }

    /// 控えがミュートなのにエンジンに効いていなければ（急ぎの送信に失敗したとき）、送り直す。
    pub(super) fn ensure_mute(&mut self) -> anyhow::Result<()> {
        if self.levels.muted && !self.host.global_muted() {
            self.host.set_global_mute(true)?;
        }
        Ok(())
    }

    pub(super) fn change_mute(&mut self, active: bool) -> anyhow::Result<()> {
        // 入れるのに失敗しても、頼まれたことは控えに残す（次に始めるときに、効くまで始めない）。
        if active {
            self.levels.muted = true;
            self.levels_dirty = true;
        }
        self.host.set_global_mute(active)?;
        self.levels.muted = active;
        self.levels_dirty = true;
        Ok(())
    }

    /// 今の値を書く。`levels_dirty` を下ろすのは、成功を見た呼び出し側。
    pub(super) fn save_levels(&self) -> anyhow::Result<()> {
        self.levels.save(&self.config_dir)
    }
}

/// 読んだ状態のうち、設定の部分。
pub(super) fn peak_config(peak: &Peak) -> PeakConfig {
    PeakConfig {
        enabled: peak.enabled,
        ceiling_db: peak.ceiling_db,
        release_ms: peak.release_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "auralyn-levels-{}-{stamp}-{name}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn levels() -> Levels {
        Levels {
            input: 0.7,
            output: 0.0,
            muted: true,
            sample: PeakConfig {
                enabled: true,
                ceiling_db: -0.1,
                release_ms: 250.0,
            },
            true_peak: PeakConfig {
                enabled: false,
                ceiling_db: -3.3,
                release_ms: 20.0,
            },
        }
    }

    #[test]
    fn missing_file_is_full_volume_without_mute_or_limits() {
        let dir = Dir::new("missing");
        let loaded = Levels::load(&dir.0).unwrap();
        assert_eq!(loaded, Levels::default());
        assert_eq!((loaded.input, loaded.output), (1.0, 1.0));
        assert!(!loaded.muted && !loaded.sample.enabled && !loaded.true_peak.enabled);
    }

    #[test]
    fn saved_values_including_zero_and_mute_come_back_exactly() {
        let dir = Dir::new("saved");
        levels().save(&dir.0).unwrap();
        assert_eq!(Levels::load(&dir.0).unwrap(), levels());
        Levels::default().save(&dir.0).unwrap();
        assert_eq!(Levels::load(&dir.0).unwrap(), Levels::default());
    }

    #[test]
    fn damaged_or_out_of_range_files_are_errors_and_stay_untouched() {
        let dir = Dir::new("damaged");
        let path = dir.0.join(LEVELS_FILE);
        let with = |pointer: &str, bad: serde_json::Value| {
            let mut value = levels().to_json();
            *value.pointer_mut(pointer).unwrap() = bad;
            value.to_string()
        };
        for text in [
            String::new(),
            "{".into(),
            "{}".into(),
            with("/version", serde_json::json!(2)),
            with("/input", serde_json::json!(-0.1)),
            with("/output", serde_json::json!(2.1)),
            with("/output", serde_json::Value::Null),
            with("/muted", serde_json::json!("yes")),
            with("/sample/ceilingDb", serde_json::json!(0.0)),
            with("/truePeak/releaseMs", serde_json::json!(10.0)),
            with("/truePeak", serde_json::Value::Null),
        ] {
            std::fs::write(&path, &text).unwrap();
            assert!(Levels::load(&dir.0).is_err(), "{text}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }

    #[test]
    fn each_limit_keeps_its_own_config() {
        let mut changed = Levels::default();
        changed.set_limit(Limit::TruePeak, levels().sample);
        assert_eq!(changed.limit(Limit::TruePeak), levels().sample);
        assert_eq!(changed.limit(Limit::Sample), PeakConfig::default());
    }

    #[test]
    fn a_host_side_mute_is_adopted_and_never_released() {
        for (saved, host, muted, adopted) in [
            (false, false, false, false),
            (false, true, true, true),
            (true, false, true, false),
            (true, true, true, false),
        ] {
            let mut levels = Levels {
                muted: saved,
                ..Levels::default()
            };
            assert_eq!(sync_host_mute(&mut levels, host), adopted, "{saved} {host}");
            assert_eq!(levels.muted, muted, "{saved} {host}");
        }
    }

    #[test]
    fn gains_outside_the_slider_are_refused() {
        assert!([0.0, 1.0, 2.0].into_iter().all(valid_gain));
        assert!(![-0.1, 2.1, f32::NAN, f32::INFINITY]
            .into_iter()
            .any(valid_gain));
    }
}

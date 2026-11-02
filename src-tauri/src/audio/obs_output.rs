//! 送信設定は停止中に保存し、既存音声を自動で止めたり再起動したりしない。
use super::*;
use crate::audio_engine::obs_output::{Config, Status};

impl AudioHost {
    fn obs_config(&self) -> Result<Config> {
        let path = self.last_config_path.with_file_name("obs_output.json");
        if path.exists() {
            anyhow::ensure!(
                std::fs::metadata(&path)?.len() <= 4096,
                "OBS直接送信の設定が大きすぎます"
            );
            let config: Config = serde_json::from_slice(&std::fs::read(path)?)?;
            config.validate()?;
            return Ok(config);
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let config = Config {
            endpoint: format!("auralyn-{:x}-{stamp:x}", std::process::id()),
            ..Default::default()
        };
        config.validate()?;
        crate::migration::write_json(&path, &config).map_err(|e| anyhow!(e))?;
        Ok(config)
    }

    pub fn obs_output(&mut self, config: Option<Config>) -> Result<Status> {
        if let Some(next) = &config {
            next.validate()?;
            self.preflight_live_changes()?;
            anyhow::ensure!(
                !next.enabled || crate::audio_engine::obs_output::supported(),
                "この実行環境はOBS直接送信に対応していません"
            );
        }
        let stored = self.obs_config()?;
        let online = self.child.is_some() && self.reader_active.load(Ordering::Acquire);
        let mut current = if online {
            match self.execute_running_command(IpcCommand::ObsOutput { config: None })? {
                IpcResponse::ObsOutput(status) => status,
                IpcResponse::Error(error) => return Err(anyhow!(error)),
                _ => return Err(anyhow!("OBS直接送信の状態を確認できません")),
            }
        } else {
            Status::idle(stored.clone())
        };
        // 初めて設定を開いた時点で音声稼働中でも、未使用OFFの接続名は保存値を示す。
        if !current.config.enabled && !stored.enabled {
            current.config = stored.clone();
        }
        let Some(next) = config else {
            return Ok(if current.editable {
                Status::idle(stored)
            } else {
                current
            });
        };
        anyhow::ensure!(
            current.editable,
            "音声を停止してからOBS直接送信の設定を変更してください"
        );
        let path = self.last_config_path.with_file_name("obs_output.json");
        // 保存失敗時は実行中の設定へ触れない。IPC失敗時は保存値を戻す。
        crate::migration::write_json(&path, &next).map_err(|e| anyhow!(e))?;
        if online {
            let applied = self.execute_running_command(IpcCommand::ObsOutput {
                config: Some(next.clone()),
            });
            match applied {
                Ok(IpcResponse::ObsOutput(status)) => return Ok(status),
                _ => {
                    crate::migration::write_json(&path, &stored).map_err(|_| anyhow!("送信設定の保存を元へ戻せませんでした。音声を停止して設定を確認してください"))?;
                    return Err(anyhow!(
                        "OBS直接送信の設定を反映できませんでした。保存値は変更前に戻しました"
                    ));
                }
            }
        }
        Ok(Status::idle(next))
    }

    pub(super) fn prepare_obs_output(&mut self) {
        // 未使用の既定OFFでは保存先へ書き込まず、従来の起動手順を保つ。
        if !self
            .last_config_path
            .with_file_name("obs_output.json")
            .exists()
        {
            return;
        }
        let result = self.obs_config().and_then(|config| {
            match self.execute_running_command(IpcCommand::ObsOutput {
                config: Some(config),
            })? {
                IpcResponse::ObsOutput(_) => Ok(()),
                IpcResponse::Error(error) => Err(anyhow!(error)),
                _ => Err(anyhow!("OBS直接送信の設定応答が不正です")),
            }
        });
        if let Err(error) = result {
            log::warn!("OBS直接送信の保存設定を使用できません: {error}");
            let _ = self.execute_running_command(IpcCommand::ObsOutput {
                config: Some(Config::default()),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_is_persistent_and_read_does_not_spawn_engine() {
        let root = std::env::temp_dir().join(format!(
            "auralyn-obs-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut first = AudioHost::new(root.clone());
        let initial = first.obs_output(None).unwrap();
        assert!(!initial.config.enabled);
        assert!(first.child.is_none());
        let mut second = AudioHost::new(root.clone());
        assert_eq!(initial.config, second.obs_output(None).unwrap().config);
        let invalid = Config {
            endpoint: "../bad".into(),
            ..initial.config.clone()
        };
        assert!(second.obs_output(Some(invalid)).is_err());
        assert_eq!(initial.config, second.obs_output(None).unwrap().config);
        std::fs::write(root.join("obs_output.json"), b"broken").unwrap();
        assert!(second.obs_output(None).is_err());
        assert_eq!(
            std::fs::read(root.join("obs_output.json")).unwrap(),
            b"broken"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

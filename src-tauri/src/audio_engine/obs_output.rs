//! OBS直接送信の保存契約。受信側の到達確認とは区別する。
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub enabled: bool,
    pub endpoint: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: 1,
            enabled: false,
            endpoint: "auralyn".into(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == 1,
            "OBS直接送信の設定形式に対応していません"
        );
        ensure!(
            !self.endpoint.is_empty()
                && self.endpoint.len() <= 48
                && self
                    .endpoint
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "OBSの接続名は1〜48文字の英数字・_・-で指定してください"
        );
        Ok(())
    }
}

pub fn supported() -> bool {
    cfg!(all(windows, feature = "obs-source"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Unsupported,
    Disabled,
    Waiting,
    Sending,
    Quiet,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub supported: bool,
    pub config: Config,
    pub state: State,
    pub editable: bool,
    pub error: Option<String>,
    pub write_frame: u32,
}
impl Status {
    pub fn idle(config: Config) -> Self {
        let state = if !supported() {
            State::Unsupported
        } else if config.enabled {
            State::Waiting
        } else {
            State::Disabled
        };
        Self {
            supported: supported(),
            config,
            state,
            editable: true,
            error: None,
            write_frame: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unknown_or_unsafe_connection_names() {
        for name in ["", "a/b", "a\\b", "x.y", "日本語", "x\n", &"a".repeat(49)] {
            assert!(Config {
                endpoint: name.into(),
                ..Default::default()
            }
            .validate()
            .is_err());
        }
        assert!(Config {
            endpoint: "auralyn_A-1".into(),
            ..Default::default()
        }
        .validate()
        .is_ok());
        assert!(Config {
            schema_version: 2,
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(serde_json::from_str::<Config>(
            r#"{"schemaVersion":1,"enabled":true,"endpoint":"a","receiverVerified":true}"#
        )
        .is_err());
    }
}

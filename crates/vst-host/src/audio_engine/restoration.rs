//! 未公開のVSTを制御STA上で復元する。期限超過・失敗では所有値を公開しない。
use crate::{
    ipc::RestorePluginRequest,
    vst_host::instance::{ClassLoadPolicy, VstInstance, VstProcessor},
};
use anyhow::{anyhow, ensure, Context, Result};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

/// 復元で、VST 1つにかけてよい時間。再生中は、復元が戻るまで停止と緊急ミュートも待つので、長くしない。
pub(crate) const RESTORE_BUDGET_MS: u64 = 8_000;
/// アプリの起動時と用途の切り替え後に、音声の開始より前に行う復元だけに使う時間。
/// 大きな VST は、しばらく使っていないと読み込みだけで8秒を超えることがある（Ozone 12 Elements で約8.5秒を実測）。
/// 1つの段の途中では打ち切れないので、親が応答を待つ時間（`audio/deadline.rs` の B）との間に余裕を残す。
pub(crate) const STARTUP_BUDGET_MS: u64 = 20_000;
/// 子が受け付ける期限の上限。時計のずれなどでおかしな期限が来たら、読まずに断る。
pub(crate) const MAX_BUDGET_MS: u64 = 22_000;

pub(crate) struct StagedRestore {
    pub expected_ids: Option<Vec<String>>,
    pub expected_rack_revision: Option<u64>,
    pub operation_id: u64,
    pub request: RestorePluginRequest,
    pub instance: VstInstance,
    deadline: Instant,
    staged: Instant,
}

impl StagedRestore {
    #[cfg(test)]
    pub(crate) fn expire(&mut self) {
        self.deadline = Instant::now();
    }
    pub(crate) fn load(
        request: RestorePluginRequest,
        operation_id: u64,
        expires_at_ms: u64,
    ) -> Result<Self> {
        let class_id = request.class_id.clone();
        Self::load_with(request, operation_id, expires_at_ms, move |path| {
            VstInstance::load_with_class(path, class_id.as_deref(), ClassLoadPolicy::Legacy)
        })
    }

    pub(crate) fn load_with(
        request: RestorePluginRequest,
        operation_id: u64,
        expires_at_ms: u64,
        load: impl FnOnce(&str) -> Result<VstInstance>,
    ) -> Result<Self> {
        request.validate().map_err(|error| anyhow!(error))?;
        let budget = expires_at_ms
            .checked_sub(unix_ms())
            .filter(|ms| *ms > 0 && *ms <= MAX_BUDGET_MS)
            .ok_or_else(|| anyhow!("VST復元要求の期限が切れました"))?;
        let deadline = Instant::now() + Duration::from_millis(budget);
        let phase = Instant::now();
        let instance = load(&request.path).context("VSTのロードに失敗しました")?;
        log::debug!("VST restore phase=load us={}", phase.elapsed().as_micros());
        let result = Self {
            expected_ids: None,
            expected_rack_revision: None,
            operation_id,
            request,
            instance,
            deadline,
            staged: Instant::now(),
        };
        result.check_deadline()?;
        let phase = Instant::now();
        if let Some(state) = &result.request.state {
            result
                .instance
                .set_state(state)
                .context("VSTの保存状態を復元できません")?;
        }
        log::debug!("VST restore phase=state us={}", phase.elapsed().as_micros());
        result.check_deadline()?;
        Ok(result)
    }

    pub(crate) fn check_deadline(&self) -> Result<()> {
        ensure!(
            Instant::now() < self.deadline,
            "VST復元要求の期限が切れました。公開せず破棄しました"
        );
        Ok(())
    }

    pub(crate) fn finish(
        &mut self,
        setup: Option<(f64, usize, usize)>,
    ) -> Result<Option<VstProcessor>> {
        self.check_deadline()?;
        log::debug!(
            "VST restore phase=deferred_wait us={}",
            self.staged.elapsed().as_micros()
        );
        let phase = Instant::now();
        if let Some((rate, capacity, channels)) = setup {
            self.instance
                .prepare_processing(rate, capacity as i32, channels as i32)
                .context("VSTの音声処理を準備できません")?;
        }
        log::debug!(
            "VST restore phase=prepare us={}",
            phase.elapsed().as_micros()
        );
        self.check_deadline()?;
        if self.instance.needs_deferred_connection() {
            self.instance
                .finalize_connection()
                .context("VSTの遅延接続に失敗しました")?;
        }
        self.check_deadline()?;
        if setup.is_some() {
            Ok(Some(
                self.instance
                    .create_processor()
                    .ok_or_else(|| anyhow!("VST processorを作成できません"))?,
            ))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    use crate::vst_host::instance::with_mock_vst;

    fn request() -> RestorePluginRequest {
        RestorePluginRequest {
            path: "mock.vst3".into(),
            state: Some(String::new()),
            bypassed: false,
            muted: false,
            gain: 1.0,
            class_id: None,
        }
    }

    #[test]
    fn a_slow_vst_is_kept_at_startup() {
        with_mock_vst(false, |instance| {
            let started = Instant::now();
            let staged =
                StagedRestore::load_with(request(), 1, unix_ms() + STARTUP_BUDGET_MS, |_| {
                    Ok(instance)
                })
                .unwrap();
            assert!(staged.deadline > started + Duration::from_secs(15));
        });
    }

    #[test]
    fn a_deadline_beyond_the_limit_is_refused_without_loading() {
        let called = std::cell::Cell::new(false);
        let result =
            StagedRestore::load_with(request(), 1, unix_ms() + MAX_BUDGET_MS + 5_000, |_| {
                called.set(true);
                Err(anyhow!("must not load"))
            });
        assert!(result.is_err());
        assert!(!called.get());
    }
}

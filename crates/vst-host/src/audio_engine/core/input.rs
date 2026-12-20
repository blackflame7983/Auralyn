//! 入力callbackから共通キューまでの処理。開始・出力callbackの所有と分ける。
use super::*;

pub(super) enum InputStream {
    Device(cpal::Stream),
    Process(crate::audio_engine::process_capture::Controller),
}
impl InputStream {
    pub(super) fn play(&self) -> Result<()> {
        match self {
            Self::Device(stream) => stream.play().map_err(Into::into),
            Self::Process(controller) => controller.play(),
        }
    }
    pub(super) fn failure_message(&self) -> Option<&'static str> {
        match self {
            Self::Device(_) => None,
            Self::Process(c) => c.failure_message(),
        }
    }
}

// 入力callbackが所有する状態。構築時に確保し、処理時は借用だけを行う。
pub(super) struct InputCallback {
    pub(super) scan_control: Arc<super::super::channel_scan::Control>,
    pub(super) rt_channel_scan: super::super::channel_scan::ChannelScan,
    pub(super) channel_prod: <HeapRb<super::super::channel_scan::Snapshot> as Split>::Prod,
    pub(super) channels: usize,
    pub(super) input_silence: Arc<crate::audio_engine::mode_silence::Shared>,
    pub(super) input_silence_reset: u64,
    pub(super) resampler: Option<crate::audio_engine::resampling::StreamResampler>,
    pub(super) input_timing: Option<crate::audio_engine::frame_timing::InputRecorder>,
    pub(super) input_process_failed: Arc<AtomicBool>,
    pub(super) input_resampling_failed: Arc<AtomicBool>,
    pub(super) input_queue_diagnostics: Arc<QueueDiagnostics>,
    pub(super) mmcss_set_in: Arc<AtomicBool>,
    pub(super) audio_prod: <Arc<HeapRb<f32>> as Split>::Prod,
    pub(super) batch_timing: bool,
    pub(super) input_callbacks: Arc<AtomicU64>,
    pub(super) measure: Arc<crate::audio_engine::latency_measure::Bridge>,
}

impl InputCallback {
    pub(super) fn process(&mut self, data: &[f32], info: &cpal::InputCallbackInfo) {
        let Self {
            scan_control,
            rt_channel_scan,
            channel_prod,
            channels,
            input_silence,
            input_silence_reset,
            resampler,
            input_timing,
            input_process_failed,
            input_resampling_failed,
            input_queue_diagnostics,
            mmcss_set_in,
            audio_prod,
            batch_timing,
            input_callbacks,
            measure,
        } = self;
        crate::audio_engine::processing_watch::note_callback(input_callbacks);
        // 測定中だけバッファへ書く。停止中は atomic の phase を見てすぐ戻る。
        measure.capture_input(data, *channels);
        let scan_gain = scan_control.sync(&mut *rt_channel_scan);
        if rt_channel_scan.enabled() {
            for frame in data.chunks_exact(*channels) {
                for (channel, sample) in frame.iter().enumerate() {
                    rt_channel_scan.observe(channel, *sample * scan_gain);
                }
            }
            rt_channel_scan.finish_block(data.len() / *channels, &mut *channel_prod);
        }
        if input_silence.pause_input(|| {
            if *input_silence_reset != input_silence.ticket() {
                if let Some(resampler) = &mut *resampler {
                    resampler.discard_history();
                }
                if let Some(timing) = &mut *input_timing {
                    timing.invalidate();
                }
                *input_silence_reset = input_silence.ticket();
            }
        }) {
            return;
        }
        let timing_arrival = input_timing.as_ref().map_or(0, |timing| timing.now_ns());
        let received_frames = data.len() / *channels;
        if let Some(timing) = &mut *input_timing {
            timing.record_span(received_frames, timing_arrival);
        }
        if input_process_failed.load(Ordering::Acquire) {
            input_queue_diagnostics.record_input(received_frames, 0, 0, 0, 0);
            return;
        }
        if !mmcss_set_in.load(Ordering::Relaxed) {
            // SAFETY: GetCurrentThreadの疑似ハンドルをこのcallbackスレッド内だけで優先度設定に使用する。
            unsafe {
                use windows::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
                    THREAD_PRIORITY_TIME_CRITICAL,
                };
                let priority = if time_critical_audio_threads_enabled() {
                    THREAD_PRIORITY_TIME_CRITICAL
                } else {
                    THREAD_PRIORITY_HIGHEST
                };
                let _ = SetThreadPriority(GetCurrentThread(), priority);
            }
            mmcss_set_in.store(true, Ordering::Relaxed);
        }

        // Push interleaved samples as full frames to preserve channel alignment.
        // 分割された出力でも、このコールバックの転送上限は1回だけ決める。
        let mut remaining_frames = None;
        let mut accepted_prefix = crate::audio_engine::frame_timing::AcceptedPrefix::default();
        let mut generated_frames = 0;
        let mut offered_frames = 0;
        let mut accepted_frames = 0;
        let mut max_observed_slots = 0;
        let mut push_frames =
            |samples: &[f32],
             in_channels: usize,
             cohort: Option<crate::audio_engine::resampling::CohortEmission>| {
                let pushed = queue_diagnostics::push_mapped_frames(
                    &mut *audio_prod,
                    samples,
                    in_channels,
                    in_channels,
                    &mut remaining_frames,
                );
                if let Some(timing) = &mut *input_timing {
                    if *batch_timing {
                        timing.record_emission(cohort, pushed.accepted);
                    } else {
                        timing.record_direct_emission(pushed.offered, pushed.accepted);
                    }
                }
                accepted_prefix.record(pushed.offered, pushed.accepted);
                generated_frames += pushed.offered;
                offered_frames += pushed.offered;
                accepted_frames += pushed.accepted;
                max_observed_slots = max_observed_slots.max(pushed.observed_slots);
            };

        // If resampler is active, process
        if let Some(res) = &mut *resampler {
            // We assume input data matches configured channels
            // エラーは固定サイズのenum。RT側で文字列化・ログ出力しない。
            res.process_realtime_observed(
                data,
                |output, cohort| push_frames(output, *channels, cohort),
                input_process_failed,
                input_resampling_failed,
            );
        } else {
            // Passthrough
            push_frames(data, *channels, None);
        }
        input_queue_diagnostics.record_input(
            received_frames,
            generated_frames,
            offered_frames,
            accepted_frames,
            max_observed_slots,
        );
        if let Some(timing) = &mut *input_timing {
            if *batch_timing
                && (!accepted_prefix.valid() || input_process_failed.load(Ordering::Acquire))
            {
                // 音声は既存経路のまま。生成prefixを保証できない観測だけを失効する。
                timing.invalidate();
            }
            timing.record(
                if *batch_timing {
                    generated_frames
                } else {
                    received_frames
                },
                accepted_frames,
                timing_arrival,
                Some(info.timestamp().callback),
            );
        }
    }
}

impl Engine {
    pub(super) fn validate_input_start(&self, command: &Command) -> Result<()> {
        let Command::Start {
            input_source,
            host,
            input,
            output,
            input_id,
            output_id,
            ..
        } = command
        else {
            return Ok(());
        };
        let new_source = input_source
            .as_ref()
            .is_some_and(|s| s.source != crate::input_source::Config::default());
        let current_source = self
            .input_source
            .as_ref()
            .is_some_and(|s| s.source != crate::input_source::Config::default());
        anyhow::ensure!(
            input_source.is_some() || !current_source,
            "入力形式を確認できません。入力元を明示して開始してください"
        );
        anyhow::ensure!(
            self.output_stream.is_none() || !(new_source || current_source),
            "音声を停止してから入力元・用途を変更してください"
        );
        anyhow::ensure!(
            !new_source || !self.live_modes.armed,
            "本番保護を解除してから入力を変更してください"
        );
        anyhow::ensure!(
            !new_source || !self.live_output_config.split_processing,
            "この入力は処理分離に未対応です。単一の処理経路を使ってください"
        );
        if let Some(source) = input_source {
            source.validate().map_err(anyhow::Error::msg)?;
            if matches!(
                source.source,
                crate::input_source::Config::ProcessLoopback(_)
            ) {
                anyhow::ensure!(host.eq_ignore_ascii_case("wasapi") && input.is_none() && input_id.is_none() && output_id.is_some(),
                    "アプリ入力はWASAPIの単独入力で使用してください。機器入力を同時に指定できません");
            }
            if matches!(
                source.source,
                crate::input_source::Config::Device {
                    purpose: crate::input_source::Purpose::Music
                }
            ) && host.eq_ignore_ascii_case("wasapi")
            {
                // 呼び出し元の指定名に循環があれば即座に拒否する。
                validate_music_wasapi_cable_loop(
                    &source.source,
                    host,
                    input.as_deref(),
                    output.as_deref(),
                )?;
                // ID・名前（任意接尾辞含む）・省略時（既定機器）を実機へ解決し、実デバイス名で検証する。
                let (resolved_in, resolved_out) = resolve_wasapi_device_names(
                    input_id.as_deref(),
                    input.as_deref(),
                    output_id.as_deref(),
                    output.as_deref(),
                )?;
                validate_music_wasapi_cable_loop(
                    &source.source,
                    host,
                    resolved_in.as_deref().or(input.as_deref()),
                    resolved_out.as_deref().or(output.as_deref()),
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn bind_noise_input(&mut self, identity: Option<String>) {
        if self.noise_input_identity != identity {
            if let Some(previous) = self.noise_input_identity.take() {
                // アプリを多数切り替えても、マイク側の結果を退避から追い出さない。
                if self.input_learning.len() >= 64 {
                    if let Some(key) = self
                        .input_learning
                        .keys()
                        .find(|k| k.starts_with("process:"))
                        .cloned()
                    {
                        self.input_learning.remove(&key);
                    }
                }
                self.input_learning
                    .insert(previous, self.noise_learning.clone());
            }
            self.noise_learning = identity
                .as_ref()
                .and_then(|id| self.input_learning.remove(id))
                .unwrap_or_else(|| Arc::new(NoiseLearningShared::new()));
            self.noise_measurement = noise_learning::Controller::default();
        }
        self.noise_input_identity = identity;
    }
}

/// 音楽用途かつ WASAPI の機器入力で、同一 VB-CABLE の循環開始を拒否する純粋ガード。
/// Voice 用途および ASIO には適用しない。
pub(super) fn validate_music_wasapi_cable_loop(
    source: &crate::input_source::Config,
    host: &str,
    input_name: Option<&str>,
    output_name: Option<&str>,
) -> Result<()> {
    if !matches!(
        source,
        crate::input_source::Config::Device {
            purpose: crate::input_source::Purpose::Music
        }
    ) || !host.eq_ignore_ascii_case("wasapi")
    {
        return Ok(());
    }
    if let (Some(input), Some(output)) = (input_name, output_name) {
        anyhow::ensure!(
            !auralyn_core::routing::cable_loops(input, output),
            "同じ仮想ケーブルを入出力に指定すると音が循環します。別の出力先を選んでください"
        );
    }
    Ok(())
}

/// WASAPI 起動時と同じ解決順（ID → 名前 → 既定機器）で OS 側の実デバイス名を解決する。
/// 解決できた機器の名前が取得不能な場合はフェイルクローズでエラーを返し、循環チェック回避を防ぐ。
fn resolve_wasapi_device_names(
    input_id: Option<&str>,
    input_name: Option<&str>,
    output_id: Option<&str>,
    output_name: Option<&str>,
) -> Result<(Option<String>, Option<String>)> {
    use cpal::traits::{DeviceTrait, HostTrait};

    let Ok(host) = cpal::host_from_id(cpal::HostId::Wasapi) else {
        return Ok((None, None));
    };
    let in_dev = if let Some(id) = input_id {
        crate::audio_engine::devices::DeviceManager::resolve_input_device_by_id(&host, id)
    } else if let Some(name) = input_name {
        crate::audio_engine::devices::DeviceManager::resolve_input_device(&host, name)
    } else {
        host.default_input_device()
    };
    let out_dev = if let Some(id) = output_id {
        crate::audio_engine::devices::DeviceManager::resolve_output_device_by_id(&host, id)
    } else if let Some(name) = output_name {
        crate::audio_engine::devices::DeviceManager::resolve_output_device(&host, name)
    } else {
        host.default_output_device()
    };

    let resolved_in = match in_dev {
        Some(device) => Some(
            device
                .description()
                .map(|desc| desc.name().to_string())
                .map_err(|_| {
                    anyhow::anyhow!(
                        "入力機器名を確認できないため循環チェックを完了できません。機器を選び直してください"
                    )
                })?,
        ),
        None => None,
    };
    let resolved_out = match out_dev {
        Some(device) => Some(
            device
                .description()
                .map(|desc| desc.name().to_string())
                .map_err(|_| {
                    anyhow::anyhow!(
                        "出力機器名を確認できないため循環チェックを完了できません。機器を選び直してください"
                    )
                })?,
        ),
        None => None,
    };
    Ok((resolved_in, resolved_out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_learning_does_not_share_or_overwrite_the_microphone_result() {
        let mut engine = Engine::new();
        engine.bind_noise_input(Some("wasapi:microphone".into()));
        let microphone = engine.noise_learning.clone();
        microphone.accepted_rms_ppm.store(123, Ordering::Release);
        engine.bind_noise_input(Some("process:player".into()));
        assert!(!Arc::ptr_eq(&engine.noise_learning, &microphone));
        assert_eq!(
            engine
                .noise_learning
                .accepted_rms_ppm
                .load(Ordering::Acquire),
            0
        );
        engine
            .noise_learning
            .accepted_rms_ppm
            .store(456, Ordering::Release);
        assert_eq!(microphone.accepted_rms_ppm.load(Ordering::Acquire), 123);
        engine.bind_noise_input(Some("wasapi:microphone".into()));
        assert!(Arc::ptr_eq(&engine.noise_learning, &microphone));
        assert_eq!(
            engine
                .noise_learning
                .accepted_rms_ppm
                .load(Ordering::Acquire),
            123
        );
    }

    #[test]
    fn stream_cleanup_retains_learning_ownership_across_restart_and_input_changes() {
        let mut engine = Engine::new();
        engine.bind_noise_input(Some("wasapi:microphone".into()));
        let microphone = engine.noise_learning.clone();
        microphone.profile_rms_ppm.store(1_411, Ordering::Release);
        microphone.applied_mix_ppm.store(550_000, Ordering::Release);
        microphone.has_applied_mix.store(true, Ordering::Release);
        microphone.profile_valid.store(true, Ordering::Release);

        // 同一入力の停止・再開でも、値を捨てたり確認済みとして復活させたりしない。
        engine.clear_audio_resources();
        engine.bind_noise_input(Some("wasapi:microphone".into()));
        assert!(Arc::ptr_eq(&engine.noise_learning, &microphone));
        assert!(!microphone.profile_valid.load(Ordering::Acquire));
        assert_eq!(microphone.profile_rms(), 0.001411);
        assert_eq!(microphone.applied_mix(), 0.55);

        engine.clear_audio_resources();
        engine.bind_noise_input(Some("process:player".into()));
        let process = engine.noise_learning.clone();
        assert!(!Arc::ptr_eq(&process, &microphone));
        process.profile_rms_ppm.store(8_485, Ordering::Release);
        process.applied_mix_ppm.store(680_000, Ordering::Release);
        process.has_applied_mix.store(true, Ordering::Release);
        process.profile_valid.store(true, Ordering::Release);

        // 通常停止と開始失敗の双方が通る回収を繰り返しても、退避値を失わない。
        engine.clear_audio_resources();
        engine.clear_audio_resources();
        engine.bind_noise_input(Some("wasapi:microphone".into()));
        assert!(Arc::ptr_eq(&engine.noise_learning, &microphone));
        assert_eq!(engine.noise_learning.profile_rms(), 0.001411);
        assert_eq!(engine.noise_learning.applied_mix(), 0.55);
        assert!(engine
            .noise_learning
            .has_applied_mix
            .load(Ordering::Acquire));
        assert!(!engine.noise_learning.profile_valid.load(Ordering::Acquire));

        engine.clear_audio_resources();
        engine.bind_noise_input(Some("process:player".into()));
        assert!(Arc::ptr_eq(&engine.noise_learning, &process));
        assert_eq!(engine.noise_learning.profile_rms(), 0.008485);
        assert_eq!(engine.noise_learning.applied_mix(), 0.68);
        assert!(!engine.noise_learning.profile_valid.load(Ordering::Acquire));
    }

    #[test]
    fn music_wasapi_cable_loop_is_blocked_but_voice_and_asio_are_unchanged() {
        use crate::input_source::{Config, Purpose};

        let music = Config::Device {
            purpose: Purpose::Music,
        };
        let voice = Config::Device {
            purpose: Purpose::Voice,
        };

        // 音楽用途 + WASAPI の同一 VB-CABLE 循環はサイドカー側で拒否する。
        assert!(validate_music_wasapi_cable_loop(
            &music,
            "WASAPI",
            Some("CABLE Output (VB-Audio Virtual Cable) [48kHz]"),
            Some("CABLE Input (VB-Audio Virtual Cable)"),
        )
        .is_err());
        assert!(validate_music_wasapi_cable_loop(
            &music,
            "wasapi",
            Some("CABLE-A Output (VB-Audio Cable A)"),
            Some("CABLE-A In 16ch (VB-Audio Cable A)"),
        )
        .is_err());

        // 別ケーブルや物理 DAC への出力は許可する。
        assert!(validate_music_wasapi_cable_loop(
            &music,
            "wasapi",
            Some("CABLE-A Output (VB-Audio Cable A)"),
            Some("CABLE-B Input (VB-Audio Cable B)"),
        )
        .is_ok());
        assert!(validate_music_wasapi_cable_loop(
            &music,
            "wasapi",
            Some("CABLE Output (VB-Audio Virtual Cable)"),
            Some("TOPPING USB Audio Device"),
        )
        .is_ok());

        // Voice と ASIO は現行挙動を維持する。
        assert!(validate_music_wasapi_cable_loop(
            &voice,
            "wasapi",
            Some("CABLE Output (VB-Audio Virtual Cable)"),
            Some("CABLE Input (VB-Audio Virtual Cable)"),
        )
        .is_ok());
        assert!(validate_music_wasapi_cable_loop(
            &music,
            "ASIO",
            Some("CABLE Output (VB-Audio Virtual Cable)"),
            Some("CABLE Input (VB-Audio Virtual Cable)"),
        )
        .is_ok());
    }

    #[test]
    fn music_input_allows_channel_scan_but_still_rejects_voice_learning() {
        let mut engine = Engine::new();
        engine.input_source = Some(crate::input_source::Start {
            source: crate::input_source::Config::Device {
                purpose: crate::input_source::Purpose::Music,
            },
            target: None,
        });

        assert!(!super::commands::is_voice_only_measurement_command(
            &Command::SetChannelScan { active: true }
        ));
        assert!(super::commands::is_voice_only_measurement_command(
            &Command::StartNoiseLearning { duration_ms: 1000 }
        ));
        assert!(super::commands::is_voice_only_measurement_command(
            &Command::StartVoiceCheckRecording { max_ms: 5000 }
        ));

        // 音楽入力でも SetChannelScan { active: true } は用途検証を通過する。
        assert!(engine
            .validate_command_for_input_purpose(&Command::SetChannelScan { active: true })
            .is_ok());
        assert!(engine
            .validate_command_for_input_purpose(&Command::StartNoiseLearning { duration_ms: 1000 })
            .is_err());
        assert!(!engine.scan_enabled);
        engine.set_channel_scan(true);
        assert!(engine.scan_enabled);
        engine.set_channel_scan(false);
        assert!(!engine.scan_enabled);

        // 音楽から Voice へ切り替えたとき、prepare_channel_scan が pre_gain を false へ戻すこと。
        engine.scan_control.set_pre_gain(true);
        engine.voice_input_gain = 0.5;
        engine.input_source = Some(crate::input_source::Start {
            source: crate::input_source::Config::Device {
                purpose: crate::input_source::Purpose::Voice,
            },
            target: None,
        });
        let mut voice_scan = engine.prepare_channel_scan(100);
        assert_eq!(engine.scan_control.sync(&mut voice_scan), 0.5);
    }

    #[test]
    fn engine_pass_through_test_enforces_preconditions_and_respects_emergency_mute() {
        let mut engine = Engine::new();
        // 停止中は開始拒否。
        assert!(engine.start_pass_through_test_internal(1, 5).is_err());

        // ストリーム世代とミュート・音量前提の検証。
        engine.begin_stream_generation();
        let gen = engine.current_stream_generation().expect("generation");
        engine.output_gain = 0.8;
        engine.global_mute = false;

        // 停止状態のままなら拒否されるが、制御フラグを直接開始して緊急ミュート非干渉を実 Engine で検証する。
        assert!(engine.pass_through_control.start(10, gen, 10));
        assert!(engine.pass_through_control.is_active_for(gen));

        // 緊急ミュート ON で通過確認テストが即無効化され、global_mute=true・output_gain=0.8 がそのまま維持される。
        engine.set_global_mute_intent(true);
        assert!(!engine.pass_through_control.is_active_for(gen));
        assert!(engine.global_mute);
        assert_eq!(engine.output_gain, 0.8);

        // ミュート中は開始を拒否。
        assert!(engine.start_pass_through_test_internal(11, 5).is_err());

        // 出力音量 0% のときも拒否。
        engine.set_global_mute_intent(false);
        engine.output_gain = 0.0;
        assert!(engine.start_pass_through_test_internal(12, 5).is_err());

        // clear_audio_resources でも確実に無効化される。
        assert!(engine.pass_through_control.start(13, gen, 10));
        assert!(engine.pass_through_control.is_active_for(gen));
        engine.clear_audio_resources();
        assert!(!engine.pass_through_control.is_active_for(gen));
    }
}

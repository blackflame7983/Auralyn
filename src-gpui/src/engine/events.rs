//! 中核の出来事を、メーターの値と画面への通知にする。

use super::*;
use auralyn_ui_model::recovery::{Cause, Exit};

/// ホストが `audio-engine-exited` のあとに出す旧の `audio-error` の本文。
const LEGACY_EXIT: &str = "Audio Engine Process Exited (Crash?)";

/// `audio-engine-exited` の本文（ホストの `ExitPayload`、camelCase）。`generation` は受け口（`Sink`）が足す。
fn exit(payload: &serde_json::Value) -> Exit {
    let text = |key: &str| payload.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    Exit {
        cause: Cause::parse(payload.get("cause").and_then(|v| v.as_str()).unwrap_or("")),
        op: text("op"),
        path: text("path"),
        class_id: text("classId"),
        name: text("name"),
        host: text("host"),
        input: text("input"),
        output: text("output"),
        settling: text("phase").as_deref() == Some("settling"),
        engine: payload.get("generation").and_then(|v| v.as_u64()),
        ..Exit::default()
    }
}

pub(super) fn on_event(
    event: &str,
    payload: serde_json::Value,
    levels: &Mutex<LevelSlot>,
    notices: &flume::Sender<Notice>,
) {
    let notice = match event {
        "audio-level" => {
            let pair = |key: &str| -> Option<[f32; 2]> {
                let values = payload.get(key)?.as_array()?;
                match values.as_slice() {
                    [l, r] => Some([l.as_f64()? as f32, r.as_f64()? as f32]),
                    _ => None,
                }
            };
            // 形が違う値は NaN にして、画面で「更新が止まった」として扱わせる。
            let input = pair("input").unwrap_or([f32::NAN; 2]);
            let output = pair("output").unwrap_or([f32::NAN; 2]);
            let processed = payload
                .get("processed")
                .filter(|value| !value.is_null())
                .map(|_| pair("processed").unwrap_or([f32::NAN; 2]));
            let reductions = payload
                .get("reduction_db")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            let speech = payload.get("speech").and_then(|value| value.as_bool());
            let mut slot = levels.lock().unwrap_or_else(|e| e.into_inner());
            slot.seq += 1;
            slot.add(reductions, speech);
            slot.input = input;
            slot.output = output;
            slot.processed = processed;
            slot.received_at = Some(Instant::now());
            return;
        }
        "audio-stopped" => Notice::Stopped,
        "audio-channel-scan" => Notice::ChannelLevels(
            payload
                .as_array()
                .map(|levels| {
                    levels
                        .iter()
                        .map(|level| level.as_f64().map_or(0.0, |v| v as f32))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        "audio-channel-scan-sample" => {
            let generation = payload
                .get("generation")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let seq = payload.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
            let peaks = payload
                .get("peaks")
                .and_then(|v| v.as_array())
                .map(|levels| {
                    levels
                        .iter()
                        .map(|level| level.as_f64().map_or(0.0, |v| v as f32))
                        .collect()
                })
                .unwrap_or_default();
            Notice::ChannelScanSample {
                generation,
                seq,
                peaks,
            }
        }
        "audio-engine-exited" => Notice::EngineExited(exit(&payload)),
        // 落ちたことは上の詳しい出来事で伝えるので、あとに続く旧の通知は出さない。
        "audio-error" if payload.as_str() == Some(LEGACY_EXIT) => return,
        "audio-error" | "audio-stream-error" => Notice::StreamError(
            payload
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| payload.to_string()),
        ),
        "voice-check-state" => {
            let ms = |key: &str| payload.get(key).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            Notice::Recording(Recording {
                state: VoiceState::parse(
                    payload.get("state").and_then(|v| v.as_str()).unwrap_or(""),
                ),
                position_ms: ms("position_ms"),
                duration_ms: ms("duration_ms"),
            })
        }
        // 録り終えたあとに1度だけ届く。形が違えば描かない（録った音は保存・試聴できる）。
        "voice-check-envelope" => {
            let peaks = |key: &str| -> Option<Vec<f32>> {
                payload
                    .get(key)?
                    .as_array()?
                    .iter()
                    .map(|peak| peak.as_f64().map(|peak| peak as f32))
                    .collect()
            };
            match peaks("raw_peaks")
                .zip(peaks("processed_peaks"))
                .and_then(|(raw, processed)| Envelope::new(raw, processed))
            {
                Some(envelope) => Notice::Envelope(envelope),
                None => return,
            }
        }
        "global-mute-changed" => Notice::Muted(payload.as_bool().unwrap_or(true)),
        "global-bypass-changed" => Notice::Bypassed(payload.as_bool().unwrap_or(false)),
        _ => return,
    };
    let _ = notices.send(notice);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_event_updates_slot_without_notice() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, rx) = flume::unbounded();
        on_event(
            "audio-level",
            serde_json::json!({"input": [0.25, 0.5], "output": [0.75, 1.0], "stream_generation": "1:3"}),
            &levels,
            &tx,
        );
        let slot = *levels.lock().unwrap();
        assert_eq!(slot.seq, 1);
        assert_eq!(slot.input, [0.25, 0.5]);
        assert_eq!(slot.output, [0.75, 1.0]);
        assert_eq!(slot.processed, None);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn level_event_reads_processed_beside_input_and_output() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, _rx) = flume::unbounded();
        on_event(
            "audio-level",
            serde_json::json!({"input": [0.25, 0.5], "output": [0.0, 0.0], "processed": [0.5, 0.4],
                "reduction_db": {"noise": -12.0}, "speech": true}),
            &levels,
            &tx,
        );
        assert_eq!(levels.lock().unwrap().processed, Some([0.5, 0.4]));
        assert_eq!(levels.lock().unwrap().reductions.noise, Some(-12.0));
        assert_eq!(levels.lock().unwrap().reductions.voice, None);
        assert_eq!(levels.lock().unwrap().speech, Some(true));

        on_event(
            "audio-level",
            serde_json::json!({"input": [0.1, 0.1], "output": [0.1, 0.1], "processed": "x"}),
            &levels,
            &tx,
        );
        assert!(levels.lock().unwrap().processed.unwrap()[0].is_nan());
        assert_eq!(
            levels.lock().unwrap().speech,
            None,
            "声向けの処理を通していない"
        );
    }

    /// 画面が読む前に通知が続いても、下げた量は一番強い値、発声は1度でも話したかを残す。
    #[test]
    fn levels_between_reads_keep_the_strongest_reduction_and_any_speech() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, _rx) = flume::unbounded();
        let level = |noise: f32, speech: bool| {
            on_event(
                "audio-level",
                serde_json::json!({"input": [0.1, 0.1], "output": [0.1, 0.1],
                    "reduction_db": {"noise": noise}, "speech": speech}),
                &levels,
                &tx,
            )
        };
        level(-12.0, true);
        level(-2.0, false);
        let slot = levels.lock().unwrap().take();
        assert_eq!(slot.seq, 2);
        assert_eq!(slot.reductions.noise, Some(-12.0));
        assert_eq!(slot.speech, Some(true));
        // 読んだあとは重ね直す。
        level(-2.0, false);
        let slot = levels.lock().unwrap().take();
        assert_eq!(slot.reductions.noise, Some(-2.0));
        assert_eq!(slot.speech, Some(false));
    }

    #[test]
    fn malformed_level_becomes_nan() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, _rx) = flume::unbounded();
        on_event(
            "audio-level",
            serde_json::json!({"input": [0.1]}),
            &levels,
            &tx,
        );
        assert!(levels.lock().unwrap().input[0].is_nan());
    }

    #[test]
    fn mute_and_stop_events_become_notices() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, rx) = flume::unbounded();
        on_event("global-mute-changed", serde_json::json!(true), &levels, &tx);
        on_event("audio-stopped", serde_json::json!({}), &levels, &tx);
        on_event(
            "audio-conditions-changed",
            serde_json::json!(null),
            &levels,
            &tx,
        );
        assert!(matches!(rx.try_recv(), Ok(Notice::Muted(true))));
        assert!(matches!(rx.try_recv(), Ok(Notice::Stopped)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn channel_scan_becomes_levels() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, rx) = flume::unbounded();
        on_event(
            "audio-channel-scan",
            serde_json::json!([0.0, 0.5]),
            &levels,
            &tx,
        );
        let Ok(Notice::ChannelLevels(peaks)) = rx.try_recv() else {
            panic!("チャンネルの信号が届かない");
        };
        assert_eq!(peaks, [0.0, 0.5]);
    }

    #[test]
    fn engine_exit_becomes_one_notice_with_the_suspect() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, rx) = flume::unbounded();
        let payload = serde_json::json!({
            "cause": "vst_operation", "op": "restore", "path": "C:/a.vst3", "classId": "X", "name": "A",
            "generation": 3
        });
        on_event("audio-engine-exited", payload, &levels, &tx);
        on_event("audio-error", serde_json::json!(LEGACY_EXIT), &levels, &tx);
        let Ok(Notice::EngineExited(exit)) = rx.try_recv() else {
            panic!("落ちた知らせが届かない");
        };
        assert_eq!(
            exit.suspect().map(|s| s.class_id),
            Some(Some("X".to_owned()))
        );
        assert_eq!(exit.engine, Some(3));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn voice_check_envelope_becomes_a_notice_and_a_malformed_one_is_dropped() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, rx) = flume::unbounded();
        on_event(
            "voice-check-envelope",
            serde_json::json!({"raw_peaks": [0.5, 0.25], "processed_peaks": [0.25, 0.125]}),
            &levels,
            &tx,
        );
        let Ok(Notice::Envelope(envelope)) = rx.try_recv() else {
            panic!("録った音の包絡が届かない");
        };
        let after: Vec<f32> = envelope.samples().map(|sample| sample.after).collect();
        assert_eq!(after, [0.25, 0.125]);
        for payload in [
            serde_json::json!({"raw_peaks": [0.5], "processed_peaks": [0.25, 0.125]}),
            serde_json::json!({"raw_peaks": [0.5, "x"], "processed_peaks": [0.25, 0.125]}),
            serde_json::json!({"raw_peaks": [0.5]}),
        ] {
            on_event("voice-check-envelope", payload, &levels, &tx);
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn voice_check_state_becomes_a_recording() {
        let levels = Mutex::new(LevelSlot::default());
        let (tx, rx) = flume::unbounded();
        on_event(
            "voice-check-state",
            serde_json::json!({"state": "ready", "position_ms": 0, "duration_ms": 4200}),
            &levels,
            &tx,
        );
        let Ok(Notice::Recording(recording)) = rx.try_recv() else {
            panic!("録音の状態が届かない");
        };
        assert_eq!(recording.state, VoiceState::Ready);
        assert_eq!(recording.duration_ms, 4200);
    }
}

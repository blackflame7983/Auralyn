import { explicitSessionStartRequired } from '@/lib/temporarySession';
import {
    getAudioStreamSnapshot,
    readAudioErrorMessage,
    subscribeAudioStreamEvents,
    subscribeAudioStreamGeneration,
    type AudioStreamGeneration,
} from '../lib/audioStreamGeneration';
import { delay } from './internal/schedule';
import { useMessages } from '../i18n/LocaleProvider';
import { useEffect, useRef } from 'react';
import { toast } from 'sonner';
import { audioApi } from '../api/audio';
import { REVIEW_KEY } from '../api/migration';
import { readAudioPreferences } from '../lib/audioPreferences';
import { liveModesApi } from '../api/liveModes';
import { channelRoutingFor } from '@/lib/audioChannelRouting';

// 重複通知をまとめ、失敗した要求自体から次の再試行を予約する。
export function useAudioRecovery() {
    const t = useMessages();
    const tRef = useRef(t);
    useEffect(() => {
        tRef.current = t;
    }, [t]);
    useEffect(() => {
        let active = true;
        let recovering = false;
        let exhausted = false;
        let startingGeneration: number | null = null;
        let disconnectedGeneration: AudioStreamGeneration | null = null;
        let generation = 0;
        let cancelTimer: (() => void) | undefined;
        const cancel = () => {
            generation++;
            recovering = false;
            disconnectedGeneration = null;
            cancelTimer?.();
            cancelTimer = undefined;
        };
        const isSameFailedGeneration = () => {
            const snapshot = getAudioStreamSnapshot();
            if (disconnectedGeneration === null) {
                return snapshot.latest === null;
            }
            return snapshot.latest === disconnectedGeneration && snapshot.latestEnded;
        };

        const unsubscribeGeneration = subscribeAudioStreamGeneration(nextGeneration => {
            if (recovering && startingGeneration !== generation && nextGeneration !== disconnectedGeneration) {
                cancel();
            }
        });

        const unsubscribe = subscribeAudioStreamEvents({
            onStreamError: (payload, eventGeneration) => {
                const message = readAudioErrorMessage(payload);
                if (!active || recovering || exhausted || !message.includes('Stream Error')) return;
                if (explicitSessionStartRequired() || localStorage.getItem(REVIEW_KEY) === 'true') return;
                const config = readAudioPreferences();
                if (!config) return;
                const snapshot = JSON.stringify(config);
                disconnectedGeneration = eventGeneration;
                const current = ++generation;
                recovering = true;
                const valid = () => active && current === generation && isSameFailedGeneration();

                const schedule = (attempt: number) => {
                    cancelTimer?.();
                    cancelTimer = delay(attempt * 2000, () => void retry(attempt));
                };
                const retry = async (attempt: number) => {
                    if (!valid()) {
                        if (active && current === generation && !isSameFailedGeneration()) cancel();
                        return;
                    }
                    if (explicitSessionStartRequired() || localStorage.getItem(REVIEW_KEY) === 'true'
                        || JSON.stringify(readAudioPreferences()) !== snapshot) {
                        cancel();
                        return;
                    }
                    try {
                        const mode = await liveModesApi.request({ action: 'snapshot' });
                        if (!valid()) {
                            if (active && current === generation && !isSameFailedGeneration()) cancel();
                            return;
                        }
                        let recovery = config;
                        if (mode.armed) {
                            const actual = (await audioApi.getAudioState()).config;
                            if (!valid()) {
                                if (active && current === generation && !isSameFailedGeneration()) cancel();
                                return;
                            }
                            if (!actual?.host || !actual.input || !actual.output || !actual.input_id || !actual.output_id || !actual.sample_rate || !actual.buffer_size) throw new Error('本番保護中の具体的なデバイス設定を確認できません');
                            recovery = { ...config, host: actual.host, input: actual.input, output: actual.output, inputId: actual.input_id, outputId: actual.output_id, sampleRate: actual.sample_rate, bufferSize: actual.buffer_size };
                        }
                        if (!valid()) {
                            if (active && current === generation && !isSameFailedGeneration()) cancel();
                            return;
                        }
                        // ストリームだけを再開する。プロセスを破棄するとVSTとパラメーターも失う。
                        startingGeneration = current;
                        try {
                            if (mode.armed) await audioApi.start(recovery.host, recovery.input, recovery.output, recovery.bufferSize, recovery.sampleRate, recovery.inputId, recovery.outputId);
                            else await audioApi.start(recovery.host, recovery.input, recovery.output, recovery.bufferSize, recovery.sampleRate, recovery.inputId, recovery.outputId, undefined, channelRoutingFor(recovery));
                        } finally {
                            // 古い要求の終了で、後から始まった復旧のStart所有権を解除しない。
                            if (startingGeneration === current) startingGeneration = null;
                        }
                        if (!active || current !== generation) return;
                        recovering = false;
                        disconnectedGeneration = null;
                        toast.success(tRef.current('audioNotices.reconnected'));
                    } catch {
                        if (!valid()) {
                            if (active && current === generation && !isSameFailedGeneration()) cancel();
                            return;
                        }
                        if (attempt < 3) schedule(attempt + 1);
                        else {
                            recovering = false;
                            disconnectedGeneration = null;
                            exhausted = true;
                            toast.error(tRef.current('audioNotices.reconnectFailed'), {
                                description: tRef.current('audioNotices.checkDevices'),
                            });
                        }
                    }
                };
                toast.warning(tRef.current('audioNotices.disconnected'), {
                    description: tRef.current('audioNotices.retrying'), duration: 5000,
                });
                schedule(1);
            },
            onStarted: (_payload, startedGeneration) => {
                if (!recovering) {
                    exhausted = false;
                    return;
                }
                if (startingGeneration !== generation && startedGeneration !== disconnectedGeneration) {
                    cancel();
                }
            },
            onStopped: () => {
                // 自分のStartも停止通知を出すため、要求中以外の停止だけをキャンセルとする。
                if (startingGeneration !== generation) cancel();
            },
            onManualStop: () => {
                cancel();
            },
            onError: () => {
                cancel();
                exhausted = true;
            },
            onEngineExited: () => {
                cancel();
                exhausted = true;
            },
        });
        return () => {
            active = false;
            cancel();
            unsubscribeGeneration();
            unsubscribe();
        };
    }, []);
}

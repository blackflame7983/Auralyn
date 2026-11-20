import { useCallback, useEffect, useRef, useState } from 'react';
import { audioApi } from '@/api/audio';
import { readOutputGainStatus, restoreSavedOutputGain, setOutputGain as applyOutputGain } from '@/api/outputGain';
import { delay, every } from '@/hooks/internal/schedule';
import { useMessages } from '@/i18n/LocaleProvider';
import { addAppVisibilityListener, isAppHidden, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';
import { clientErrorNotice, type ClientErrorNotice } from '@/lib/clientError';
import { renderNotice } from '@/components/features/AudioSettings/settingsNotice';

let mountedControls = 0;

export function useOutputGainControl() {
    const rejectSecondMount = import.meta.env.DEV || import.meta.env.MODE === 'test';
    useEffect(() => {
        mountedControls += 1;
        if (mountedControls > 1 && rejectSecondMount) {
            mountedControls -= 1;
            throw new Error('OutputGainControl is already mounted');
        }
        return () => { mountedControls -= 1; };
    }, [rejectSecondMount]);

    const t = useMessages();
    const [outputGain, setOutputGain] = useState<number>(() => {
        const saved = localStorage.getItem('vst_host_output_gain');
        return saved ? parseFloat(saved) : 100;
    });
    const outputGainDebounce = useRef<(() => void) | null>(null);
    const gainRequestGeneration = useRef(0);
    const [gainError, setGainError] = useState<{ notice: ClientErrorNotice; requestedGain: number } | null>(null);
    const [gainRestoreError, setGainRestoreError] = useState<ClientErrorNotice | null>(null);
    const gainMessage = renderNotice(t, gainError?.notice ?? gainRestoreError);

    const handleOutputGainChange = useCallback((values: number[]) => {
        const generation = ++gainRequestGeneration.current;
        setGainError(null);
        window.dispatchEvent(new Event('output-gain-intent'));
        const pct = values[0];
        setOutputGain(pct);
        outputGainDebounce.current?.();
        outputGainDebounce.current = delay(30, () => {
            // 状態取得で表示が実値へ戻っても、失敗した要求値を再試行できるように残す。
            applyOutputGain(pct / 100).catch((e) => {
                if (generation === gainRequestGeneration.current) setGainError({ notice: clientErrorNotice(e), requestedGain: pct });
            });
        });
    }, []);

    // reloadは読取だけ。実際の開始通知を受けた時だけ保存gainの初期化を行う。
    useEffect(() => {
        let disposed = false;
        let refreshing = false;
        let applying = false;
        let applyAgain = false;
        let restorePending = false;
        let stopPolling: (() => void) | undefined;
        const applyGain = async () => {
            if (disposed) return;
            if (applying) {
                applyAgain = true;
                return;
            }
            applying = true;
            const saved = localStorage.getItem('vst_host_output_gain');
            const pct = saved ? parseFloat(saved) : 100;
            try {
                // 保存音量の初期化は観測に付随する処理。新しいchildは要求しない。
                const process = await audioApi.getAudioState();
                if (disposed) return;
                if (!process.is_running) {
                    restorePending = true;
                    setGainRestoreError(null);
                    return;
                }
                await restoreSavedOutputGain(pct / 100);
                restorePending = false;
                if (!disposed) setGainRestoreError(null);
            } catch (e) {
                restorePending = true;
                if (!disposed) setGainRestoreError(clientErrorNotice(e));
            } finally {
                applying = false;
                if (applyAgain && !disposed) {
                    applyAgain = false;
                    void applyGain();
                }
            }
        };

        const sync = (event: Event) => {
            if (!disposed) setOutputGain((event as CustomEvent<number>).detail);
        };
        window.addEventListener('output-gain-sync', sync);
        const refresh = async () => {
            if (refreshing || isAppHidden()) return;
            refreshing = true;
            try {
                if (restorePending) await applyGain();
                else {
                    const process = await audioApi.getAudioState();
                    if (disposed || !process.is_running) return;
                    const state = await readOutputGainStatus();
                    if (!disposed && state.settled && !state.streamFailed && Number.isFinite(state.confirmedGain)) {
                        setOutputGain(state.confirmedGain * 100);
                    }
                }
            } catch {
                /* エンジン停止中は保存値を維持する。 */
            } finally {
                refreshing = false;
            }
        };
        // mount直後のstatusはLSへ公開しない。初回bootstrap待ちの保存音量を保持する。
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: () => { void applyGain(); },
        });
        const initialize = async () => {
            try {
                await ensureAudioStreamSubscriptions();
                if (disposed) return;
                await refresh();
                if (!disposed) stopPolling = every(1000, () => void refresh());
            } catch (e) {
                if (!disposed) setGainRestoreError(clientErrorNotice(e));
            }
        };
        void initialize();
        const visibility = () => { if (!isAppHidden()) void refresh(); };
        addAppVisibilityListener(visibility);

        return () => {
            disposed = true;
            stopPolling?.();
            removeAppVisibilityListener(visibility);
            window.removeEventListener('output-gain-sync', sync);
            unsubscribeAudio();
        };
    }, []);

    useEffect(() => () => { outputGainDebounce.current?.(); }, []);

    return {
        outputGain,
        gainError,
        gainMessage,
        handleOutputGainChange,
    };
}

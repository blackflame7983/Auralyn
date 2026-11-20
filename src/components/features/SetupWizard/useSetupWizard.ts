import { createElement } from 'react';
import { LocalizedMessage } from '@/i18n/LocaleProvider';
import { useState, useEffect, useRef, useSyncExternalStore } from 'react';
import { audioApi, type AudioConfig, type AudioDevice, type AudioStateInfo, type AudioStoppedPayload } from '../../../api/audio';
import { saveBeginnerMode } from '../../../hooks/useBeginnerMode';
import { toast } from 'sonner';
import { listen } from '@tauri-apps/api/event';
import { effectiveAsioChannels, isAsioHost, isVirtualOutput, verifiedDefaultOutput, recommendMicrophone, recommendPcAudioInput, sortWizardInputs, type MusicCheckAnswer, type MusicCheckPhase, type RewindTarget, type WizardConfig, type WizardState, type UserGoal, type SetupWizardModalProps } from './wizardModel';
import { createArrivalTracker, type ArrivalTracker } from './soundArrival';
import type { ChannelRouting } from '@/lib/audioChannelRouting';
import { readAudioPreferences, type AudioPreferences } from '@/lib/audioPreferences';
import { deviceInput } from '@/lib/inputSource';
import { resumableInputSource } from '@/lib/processInputRestore';
import { DISPLAY_PURPOSE_KEY } from '@/lib/displayPurpose';
import { USAGE_DEVICES_KEY } from '@/lib/usageDevices';
import { currentUsage, rememberSetupUsage, snapshotStorage } from '@/lib/usageSwitch';
import { resolveAudioDevice } from '@/lib/audioDevices';

// ウィザードの選択・音声操作・開始前状態の復元を描画から分離する。
export function useSetupWizard({ isOpen, onClose, onApplyConfig, onRestoreConfig, onCompleted, initialGoal }: SetupWizardModalProps) {

    const [audioStartError, setAudioStartError] = useState('');
    // 失敗したあと、元へ戻せなかった対象。空なら、音声・画面が持つ接続・保存した設定のすべてを戻せている。
    const [rewindFailed, setRewindFailed] = useState<RewindTarget[]>([]);
    // 選択は、完了後に VST のページを開くかどうか。数値の詳細は VST を選んだときだけ有効にする。
    const [panelChoice, setPanelChoice] = useState(false);
    // 音楽鑑賞の手順4で、聞こえたか・あとで確かめるかを答える。確認の音声が動いている間だけ有効で、始め直すたびに持ち越さない。
    const [musicCheckAnswer, setMusicCheckAnswer] = useState<MusicCheckAnswer | null>(null);
    const [musicPhase, setMusicPhase] = useState<MusicCheckPhase>('idle');
    // 確認の音声に音が届いたかは、自分の音声の番号がついた通知だけで決める（soundArrival.ts）。画面の状態はここから導く。
    const [tracker] = useState<ArrivalTracker>(() => createArrivalTracker());
    const arrivalState = useSyncExternalStore(tracker.subscribeState, tracker.state);
    const musicLive = arrivalState.status === 'waiting' || arrivalState.status === 'arrived';
    // 確かめた音声の、開始の応答。保存して開始では、これを使ってそのまま本番にする。
    const confirmedRef = useRef<AudioConfig | null>(null);
    // 通知の購読が始まったこと。確認の音声は、これを待ってから始める。
    const listenersReadyRef = useRef<Promise<unknown>>(Promise.resolve());
    const musicGoalRef = useRef(false);
    // 音楽鑑賞の確認のセッションが Rust にあるか。元の状態は Rust が持つので、戻す・取り消す操作は、取り消しを1回呼ぶだけにする。
    const musicSessionRef = useRef(false);
    // 声の確認が自分で始めた音声の番号。戻す・止めるのは、今動いているのがこの番号のときだけ（照合と停止は Rust が同じロックの中で行う）。
    const legacyGenerationRef = useRef<string | null>(null);

    // State Preservation Logic
    const initialStateRef = useRef<AudioStateInfo | null>(null);
    const hasTouchedEngineRef = useRef(false);
    const operationRef = useRef(false);
    const devicesRequestRef = useRef(0);
    const goalOnOpen = useRef<UserGoal | null>(null);
    const selectGoalRef = useRef<(goal: UserGoal, advance?: boolean) => void>(() => {});
    const loadDevicesRef = useRef<(forceRefresh?: boolean) => Promise<unknown>>(async () => null);
    const autoSelectInputRef = useRef<() => void>(() => {});
    const [isBusy, setIsBusy] = useState(false);
    const [isCheckingConnection, setIsCheckingConnection] = useState(false);
    const [initialStateReady, setInitialStateReady] = useState(false);
    const [initialStateError, setInitialStateError] = useState(false);
    const [isCloseConfirmOpen, setIsCloseConfirmOpen] = useState(false);

    const handleCloseRequest = () => {
        if (operationRef.current || isCheckingConnection) return;
        if (state !== 'usage_selection' && state !== 'complete') {
            setIsCloseConfirmOpen(true);
            return;
        }
        void performClose();
    };

    const isOwnAudioRunning = () => {
        const { status } = tracker.state();
        return status === 'waiting' || status === 'arrived';
    };

    // 音楽鑑賞の確認を取り消す。止める・元へ戻す・別の音声に触れないの判断は、Rust がロックの中で行う。結果を画面に示す。
    const cancelMusic = async (): Promise<boolean> => {
        try {
            const outcome = await audioApi.cancelMusicCheck();
            musicSessionRef.current = false;
            tracker.release();
            confirmedRef.current = null;
            setMusicCheckAnswer(null);
            setMusicPhase('idle');
            if (outcome === 'kept_other') toast.warning(createElement(LocalizedMessage, { id: 'wizard.musicKeptOther' }));
            else if (outcome === 'restored_running') toast.info(createElement(LocalizedMessage, { id: 'guide.copy.241' }));
            else if (outcome === 'restored_stopped') toast.info(createElement(LocalizedMessage, { id: 'wizard.restoredStopped' }));
            return true;
        } catch (e) {
            console.error('Failed to cancel the music check', e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.243' }));
            return false;
        }
    };

    // 声の確認（配信・通話・自分の声を聴く）が変えた音声を、開いた時点の音声へ戻す。入力の用途を持つ音声へ切り替えたあとは、用途を明示しないと再開を拒まれる。
    // 止めるのは、自分が始めた音声（番号が一致する）だけ。別の音声が動いていれば、止めず、元の音声も開かない。
    const revertLegacyAudio = async (explicitSource: boolean): Promise<boolean> => {
        const init = initialStateRef.current;
        if (!init || !hasTouchedEngineRef.current) return true;
        try {
            const owned = await audioApi.stopOwnAudio(legacyGenerationRef.current);
            legacyGenerationRef.current = null;
            if (owned === 'not_own_busy') return true;
            if (init.is_running && init.config) {
                const saved = init.config.input_source ?? (explicitSource ? deviceInput() : undefined);
                // アプリの音声は、いま起動しているアプリの候補を引き直さないと再開できない。見つからなければ、戻せなかったとして扱う。
                const source = saved && await resumableInputSource(saved);
                if (source === null) throw new Error('The original app is not running');
                await audioApi.start(
                    init.config.host,
                    init.config.input || undefined,
                    init.config.output || undefined,
                    init.config.buffer_size || undefined,
                    init.config.sample_rate || undefined,
                    init.config.input_id, init.config.output_id, undefined, init.config.routing,
                    ...(source ? [source] as const : [])
                );
                toast.info(createElement(LocalizedMessage, { id: 'guide.copy.241' }));
            } else if (owned === 'stopped') {
                toast.info(createElement(LocalizedMessage, { id: 'guide.copy.242' }));
            }
            return true;
        } catch (e) {
            console.error("Failed to revert audio state", e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.243' }));
            return false;
        }
    };

    // 音楽の確認のセッションがあるあいだは、音声の戻しを取り消しの結果だけで決める。声の確認の停止・再開の権限は持ち込まない
    // （声の確認が変えた音声は、音楽の確認を始める前に戻してある）。
    const revertEngine = async (explicitSource: boolean): Promise<boolean> => {
        if (musicSessionRef.current) return cancelMusic();
        return revertLegacyAudio(explicitSource);
    };

    const performClose = async (next = onClose) => {
        if (operationRef.current || isCheckingConnection) return;
        operationRef.current = true;
        setIsBusy(true);
        setRewindFailed([]);

        // Revert if needed
        if ((hasTouchedEngineRef.current || musicSessionRef.current) && initialStateRef.current && !await revertEngine(false)) {
            // 閉じずに残し、戻せなかったことを画面に示す。
            setRewindFailed(['audio']);
            operationRef.current = false;
            setIsBusy(false);
            return;
        }

        operationRef.current = false;
        setIsBusy(false);
        next();
        if (state === 'complete' && panelChoice) onCompleted?.(true);
        else if (state !== 'complete') {
            toast.info(createElement(LocalizedMessage, { id: 'guide.copy.244' }));
        }
    };

    const [state, setState] = useState<WizardState>('usage_selection');
    // 設定し直すときに今の目的が分かるよう、保存済みの目的を最初の画面の選択表示にだけ使う。
    const [savedGoal, setSavedGoal] = useState<UserGoal | null>(null);
    const [config, setConfig] = useState<WizardConfig>({
        goal: null,
        host: 'WASAPI',
        input: null,
        output: null,
        outputMode: 'default'
    });
    musicGoalRef.current = config.goal === 'music';
    const initialRouting = (): ChannelRouting => isAsioHost(config.host)
        ? (({ input, output }) => ({ inputChannels: input, outputRouting: { mode: 'independent', channels: output } }) as ChannelRouting)(effectiveAsioChannels(config))
        : { outputRouting: { mode: 'independent', channels: [0, config.output?.channels === 1 ? 0 : 1] } };
    // 取得した機器は接続方式ごとに絞り込んで出す。切り替えのたびに取り直さない。
    const allDevicesRef = useRef<{ inputs: AudioDevice[]; outputs: AudioDevice[] }>({ inputs: [], outputs: [] });
    const hostRef = useRef(config.host); hostRef.current = config.host;
    const [asioAvailable, setAsioAvailable] = useState(false);

    const [availableInputs, setAvailableInputs] = useState<AudioDevice[]>([]);
    const [availableOutputs, setAvailableOutputs] = useState<AudioDevice[]>([]);
    const [isLoadingDevices, setIsLoadingDevices] = useState(false);
    const [isTestingSound, setIsTestingSound] = useState(false);
    const [inputLevel, setInputLevel] = useState(0);
    // 開いた時点で動いている入力。同じマイクを選んでいる間だけ、入力ステップでレベルを示せる。
    const [runningInput, setRunningInput] = useState<string | null>(null);

    // Initial Fetch when Opened
    useEffect(() => {
        let active = true;
        if (isOpen) {
            goalOnOpen.current = initialGoal ?? null;
            setAudioStartError('');
            try {
                const saved = localStorage.getItem('vst_host_setup_goal');
                const goal = saved === 'local' ? 'listening' : saved;
                setSavedGoal(goal === 'obs' || goal === 'discord' || goal === 'listening' || goal === 'music' || goal === 'other' ? goal : null);
            } catch { setSavedGoal(null); }
            setInitialStateReady(false);
            setPanelChoice(false);
            setInitialStateError(false);
            void loadDevicesRef.current();
            // Capture initial state
            audioApi.getAudioState().then(async s => {
                // プロセスが常駐していてもストリームは停止している場合がある。
                const stream = s.is_running && s.config ? await audioApi.getAudioStreamState() : null;
                if (!active) return;
                // Initial state captured for revert
                initialStateRef.current = { ...s, is_running: !!stream?.running && !stream.streamFailed };
                setRunningInput(initialStateRef.current.is_running ? s.config?.input ?? null : null);
                hasTouchedEngineRef.current = false;
                setInitialStateReady(true);
            }).catch(() => {
                if (active) setInitialStateError(true);
            });
        } else {
            goalOnOpen.current = null;
            // Reset state on close
            setState('usage_selection');
            setConfig({
                goal: null,
                host: 'WASAPI',
                input: null,
                output: null,
                outputMode: 'default'
            });
            setIsTestingSound(false);
            setInputLevel(0);
            setRunningInput(null);
            setMusicCheckAnswer(null);
            setMusicPhase('idle');
            tracker.reset();
            confirmedRef.current = null;
            musicSessionRef.current = false;
            legacyGenerationRef.current = null;
            hasTouchedEngineRef.current = false;
            initialStateRef.current = null;
        }
        return () => { active = false; devicesRequestRef.current += 1; };
    }, [isOpen, initialGoal, tracker]);

    // Meter Listener
    useEffect(() => {
        if (!isOpen) return;

        const unlistenPromise = listen<{ input: number[], output: number[] }>('audio-level', (event) => {
            // Calculate max input level (Linear 0.0 - 1.0+)
            const maxIn = Math.max(event.payload.input[0], event.payload.input[1]);
            setInputLevel(maxIn);
        });
        const errorListeners = ['audio-error', 'audio-stream-error'].map(name => listen(name, () => {
            setIsTestingSound(false);
            setInputLevel(0);
        }));

        return () => {
            void unlistenPromise.then(unlisten => unlisten());
            errorListeners.forEach(promise => { void promise.then(unlisten => unlisten()); });
        };
    }, [isOpen]);

    // 音楽鑑賞の確認の音声の通知。開いたときから購読し、確認の音声は、購読が始まってから始める。
    useEffect(() => {
        if (!isOpen) return;
        tracker.reset();
        const subscriptions = [
            listen<{ input?: unknown; stream_generation?: string }>('audio-level', event => tracker.level(event.payload?.stream_generation, event.payload?.input)),
            listen<{ stream_generation?: string }>('audio-started', event => tracker.started(event.payload?.stream_generation)),
            listen<AudioStoppedPayload>('audio-stopped', event => tracker.stopped(event.payload)),
            // 番号のない通知（audio-error・audio-stream-error）では、終わった扱いにしない。エンジンの番号か、ストリームの番号がついた通知だけを使う。
            listen<{ engine_generation?: number }>('audio-engine-lost', event => tracker.lost(event.payload?.engine_generation)),
            listen<{ stream_generation?: string }>('audio-stream-failed', event => tracker.failed(event.payload?.stream_generation)),
        ];
        listenersReadyRef.current = Promise.all(subscriptions);
        return () => {
            subscriptions.forEach(promise => { void promise.then(unlisten => unlisten()); });
            tracker.reset();
        };
    }, [isOpen, tracker]);

    // Auto-select input when devices are loaded (if not already selected)
    useEffect(() => {
        if ((!isAsioHost(config.host) || initialStateReady) && state === 'input_selection' && !config.input && availableInputs.length > 0) {
            autoSelectInputRef.current();
        }
    }, [availableInputs, state, config.host, config.input, config.goal, initialStateReady]);

    // 選んだ接続方式の機器だけを出し、別ホストの機器を誤って起動しない。ASIO は入出力が同じ機器のものだけを候補にする。
    const normalizeDevices = (devices: { inputs: AudioDevice[]; outputs: AudioDevice[] }, host: string) => {
        const ofHost = (device: AudioDevice) => device.host.toLowerCase() === host.toLowerCase();
        if (!isAsioHost(host)) return { inputs: devices.inputs.filter(ofHost), outputs: devices.outputs.filter(ofHost) };
        const outputs = devices.outputs.filter(ofHost);
        return { inputs: sortWizardInputs(devices.inputs.filter(device => ofHost(device) && !!asioOutputFor(device, outputs)), host), outputs };
    };
    const asioOutputFor = (input: AudioDevice, outputs: AudioDevice[]) => {
        const sameName = outputs.filter(device => device.name === input.name);
        return sameName.find(device => !!input.id && device.id === input.id) ?? (sameName.length === 1 ? sameName[0] : null);
    };

    const loadDevices = async (forceRefresh: boolean = false) => {
        const request = ++devicesRequestRef.current;
        setIsLoadingDevices(true);
        try {
            const devices = await audioApi.getDevices(forceRefresh);
            if (request !== devicesRequestRef.current) return null;
            allDevicesRef.current = devices;
            setAsioAvailable(normalizeDevices(devices, 'ASIO').inputs.length > 0);
            const { inputs, outputs } = normalizeDevices(devices, hostRef.current);

            setAvailableInputs(inputs);
            setAvailableOutputs(outputs);
            setConfig(prev => {
                const input = inputs.find(d => d.name === prev.input?.name) || null;
                return {
                    ...prev, input,
                    output: isAsioHost(prev.host) ? input && asioOutputFor(input, outputs)
                        : prev.outputMode === 'default' ? verifiedDefaultOutput(outputs)
                        : outputs.find(d => d.name === prev.output?.name) || null,
                };
            });
            const goal = goalOnOpen.current;
            goalOnOpen.current = null;
            if (goal) selectGoalRef.current(goal);
            return { inputs, outputs };
        } catch (e) {
            if (request !== devicesRequestRef.current) return null;
            console.error("Failed to load devices", e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.245' }));
            return null;
        } finally {
            if (request === devicesRequestRef.current) setIsLoadingDevices(false);
        }
    };

    loadDevicesRef.current = loadDevices;

    const handleRescanVirtualDevices = async () => {
        const refreshed = await loadDevices(true);
        if (!refreshed) return;

        const virtualOutputs = refreshed.outputs.filter(isVirtualOutput);

        if (virtualOutputs.length > 0) {
            setConfig(prev => ({ ...prev, output: prev.outputMode === 'broadcast'
                ? virtualOutputs.find(d => d.name === prev.output?.name) || (virtualOutputs.length === 1 ? virtualOutputs[0] : null)
                : prev.output }));
            toast.success(createElement(LocalizedMessage, { id: 'guide.copy.246' }));
        } else {
            setConfig(prev => ({ ...prev, output: prev.outputMode === 'broadcast' ? null : prev.output }));
            toast.warning(createElement(LocalizedMessage, { id: 'guide.copy.247' }));
        }
    };

    const autoSelectInput = () => {
        if (availableInputs.length === 0) return;

        // ASIOは保存済みの汎用driverも尊重し、おすすめで選び直さない。
        const native = initialStateRef.current?.config;
        const saved = native ? { host: native.host, input: native.input, inputId: native.input_id } : readAudioPreferences();
        const savedAsio = isAsioHost(config.host) && saved && isAsioHost(saved.host)
            ? resolveAudioDevice(availableInputs, config.host, saved.input, saved.inputId)
            : undefined;
        const current = savedAsio ?? availableInputs.find(device => device.name === runningInput && !isVirtualOutput(device));
        const input = config.goal === 'music' ? recommendPcAudioInput(availableInputs) : current ?? recommendMicrophone(availableInputs);
        if (input) setConfig(prev => ({ ...prev, input }));
    };
    autoSelectInputRef.current = autoSelectInput;

    // --- Actions ---

    /** 入力の手順で接続方式を切り替える。機器とチャンネルは選び直す（#291）。 */
    const selectHost = (host: 'WASAPI' | 'ASIO') => {
        if (hostRef.current === host) return;
        hostRef.current = host;
        const { inputs, outputs } = normalizeDevices(allDevicesRef.current, host);
        setAvailableInputs(inputs);
        setAvailableOutputs(outputs);
        setConfig(prev => ({ ...prev, host, input: null, output: isAsioHost(host) ? null : verifiedDefaultOutput(outputs), outputMode: 'default', asioChannels: undefined }));
    };
    const selectAsioChannels = (side: 'input' | 'output', pair: [number, number]) => setConfig(prev => ({
        ...prev, asioChannels: { ...effectiveAsioChannels(prev), [side]: pair },
    }));

    const selectGoal = (goal: UserGoal, advance = true) => {
        // PCの再生音は WASAPI の仮想ケーブルから受けるため、ASIO を選んでいても WASAPI に戻す。
        if (goal === 'music') selectHost('WASAPI');
        setConfig(prev => goal === 'music' && prev.goal !== 'music'
            // 聴く機器は利用者が名前で選ぶ。Windows既定の機器を黙って選ばない。
            ? { ...prev, goal, input: null, outputMode: 'monitor', output: null }
            : prev.goal === 'music' && goal !== 'music'
                // 音楽鑑賞で選んだ聴く機器を、ほかの用途へ持ち越さない。selectHost の一覧更新はまだ反映されていないため、出力は取得済みの全機器から求める。
                ? { ...prev, goal, input: null, outputMode: 'default', output: verifiedDefaultOutput(normalizeDevices(allDevicesRef.current, hostRef.current).outputs) }
                : { ...prev, goal });
        // 目的は保存完了時に書く。選んだだけで中断した場合、ホームの用途を変えない。
        if (advance) setState('input_selection');
        // Auto-select will trigger via useEffect if devices are ready
    };
    selectGoalRef.current = selectGoal;

    const confirmInput = () => {
        if (!config.input) {
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.250' }));
            return;
        }
        setState('output_selection');
        if (isAsioHost(config.host)) {
            // ASIO は入力と同じ機器へ返す。送り先の種類は選ばせず、チャンネルだけを決める。
            const input = config.input;
            setConfig(prev => ({ ...prev, outputMode: 'default', output: asioOutputFor(input, availableOutputs),
                // 機器に合わない組は、開始時と表示で最初の組に置き換える（effectiveAsioChannels）。
                asioChannels: prev.asioChannels }));
            return;
        }

        // 音楽鑑賞は、実機の聴く機器だけを名前で選ぶ。選んだ機器・保存済みの機器・唯一の候補を引き継ぐ。
        if (config.goal === 'music') {
            selectOutputMode('monitor');
            return;
        }

        // Smart Default for Output Mode based on Goal
        if (config.outputMode === 'default') { // Only set default if not already set (re-entry)
            if (config.goal === 'obs' || config.goal === 'discord') {
                selectOutputMode('broadcast');
            } else if (config.goal === 'listening') {
                selectOutputMode('default'); // Or monitor
            } else {
                selectOutputMode('default');
            }
        }
    };

    const selectOutputMode = (mode: 'default' | 'monitor' | 'broadcast') => {
        let targetOutput: AudioDevice | null = null;

        if (mode === 'broadcast' || mode === 'monitor') {
            // 仮想ケーブルは配信向け、それ以外はヘッドホン・スピーカー。Windows既定はこの分岐を通さない。
            const candidates = availableOutputs.filter(device =>
                mode === 'broadcast' ? isVirtualOutput(device) : !isVirtualOutput(device));
            // 手順の中で選んだ出力を優先する。無ければ、開いた時点のエンジン出力（無ければ保存値）を、
            // 接続方式が同じで、この種類の候補にあるときだけ使う。候補が1つならそれを選ぶ。
            const chosen = candidates.find(device => device.name === config.output?.name);
            let remembered: AudioDevice | undefined;
            if (!chosen) {
                const native = initialStateRef.current?.config;
                const saved = native
                    ? { host: native.host, output: native.output, outputId: native.output_id }
                    : readAudioPreferences();
                if (saved && saved.host.toLowerCase() === config.host.toLowerCase()) {
                    remembered = resolveAudioDevice(candidates, config.host, saved.output, saved.outputId);
                }
            }
            targetOutput = chosen ?? remembered ?? (candidates.length === 1 ? candidates[0] : null);
        } else {
            targetOutput = verifiedDefaultOutput(availableOutputs);
        }

        setConfig(prev => ({ ...prev, outputMode: mode, output: targetOutput }));
    };

    const startSoundTest = async () => {
        if (!config.input || !config.output || !initialStateReady || operationRef.current) return false;
        if (isTestingSound) return true;
        operationRef.current = true;
        setIsBusy(true);
        setAudioStartError('');
        hasTouchedEngineRef.current = true;
        try {
            const started = await audioApi.start(config.host, config.input.name, config.output.name, undefined, undefined,
                config.input.id, config.output.id, undefined, initialRouting());
            legacyGenerationRef.current = started.stream_generation ?? null;
            setIsTestingSound(true);
            setRunningInput(config.input.name);
            toast.success(createElement(LocalizedMessage, { id: 'guide.copy.251' }));
            return true;
        } catch (e) {
            setAudioStartError(String(e));
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.252' }));
            console.error(e);
            setIsTestingSound(false);
            return false;
        } finally {
            operationRef.current = false;
            setIsBusy(false);
        }
    };

    /**
     * 音楽鑑賞の確認の音声を、Rust の確認のセッションで始める。保存設定は書かない。
     * 別の用途で動いている音声は、利用者が止めてよいと操作したとき（stopRunning）だけ止める。判断と実行は Rust が1回の操作で行う。
     * 始めた音声の番号は開始の応答で知り、その番号の通知だけを音が届いた判断に使う。
     */
    const startMusicCheck = async (stopRunning = false) => {
        if (!config.input || !config.output || !initialStateReady || operationRef.current) return false;
        if (isOwnAudioRunning()) return true;
        operationRef.current = true;
        setIsBusy(true);
        setAudioStartError('');
        setMusicPhase('starting');
        setMusicCheckAnswer(null);
        tracker.release();
        try {
            await listenersReadyRef.current;
            // 声の確認が変えた音声は、Rust が「元の状態」を記録する前に、開いた時点へ戻す。
            if (hasTouchedEngineRef.current) {
                if (!await revertLegacyAudio(false)) throw new Error('The audio changed by the voice check could not be restored');
                hasTouchedEngineRef.current = false;
            }
            musicSessionRef.current = true;
            const begun = await audioApi.beginMusicCheck({ host: config.host, input: config.input.name, output: config.output.name,
                inputId: config.input.id, outputId: config.output.id, channelRouting: initialRouting() }, stopRunning);
            if (begun.outcome === 'needs_consent') {
                setMusicPhase('consent');
                return false;
            }
            const started = begun.config;
            if (!started.stream_generation) {
                await audioApi.cancelMusicCheck();
                musicSessionRef.current = false;
                throw new Error('The started audio has no stream generation');
            }
            confirmedRef.current = started;
            tracker.claim(started.stream_generation);
            setRunningInput(config.input.name);
            setMusicPhase('idle');
            return true;
        } catch (e) {
            setAudioStartError(String(e));
            setMusicPhase('failed');
            // 開始に失敗した案内は、画面の中（手順4の文）にまとめる。通知は重ねない。
            console.error(e);
            return false;
        } finally {
            operationRef.current = false;
            setIsBusy(false);
        }
    };

    const stopSoundTest = async () => {
        if (operationRef.current) return false;
        operationRef.current = true;
        setIsBusy(true);
        try {
            // 自分が始めた音声だけを止める。別の音声が動いていれば、止めない。
            await audioApi.stopOwnAudio(legacyGenerationRef.current);
            legacyGenerationRef.current = null;
            setIsTestingSound(false);
            setInputLevel(0);
            setRunningInput(null);
            tracker.release();
            setMusicCheckAnswer(null);
            return true;
        } catch (e) {
            console.error(e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.253' }));
            return false;
        } finally {
            operationRef.current = false;
            setIsBusy(false);
        }
    };

    const reselectDevices = async (target: WizardState) => {
        if (isCheckingConnection || operationRef.current) return;
        // 音楽鑑賞では、確認を取り消して元の状態へ戻す（Rust が、別の音声に触れずに判断する）。
        if (musicSessionRef.current) {
            operationRef.current = true;
            setIsBusy(true);
            const restored = await cancelMusic();
            operationRef.current = false;
            setIsBusy(false);
            if (!restored) {
                setRewindFailed(['audio']);
                return;
            }
        } else if (hasTouchedEngineRef.current && !await stopSoundTest()) return;
        tracker.release();
        setMusicCheckAnswer(null);
        setMusicPhase('idle');
        setState(target);
    };

    /** 確認の手順へ進む。音楽鑑賞は、ほかの音声が動いていなければ、音が届くのを待つために音声を始める。 */
    const enterConfirmation = () => {
        setMusicCheckAnswer(null);
        setMusicPhase('idle');
        setState('confirmation');
        if (config.goal === 'music') void startMusicCheck();
    };

    const rewindSetup = async ({ rewindStorage, previousConfig, explicitSource }: { rewindStorage: () => boolean; previousConfig: AudioPreferences | null; explicitSource: boolean }): Promise<RewindTarget[]> => {
        const failed: RewindTarget[] = [];
        if (await revertEngine(explicitSource)) {
            hasTouchedEngineRef.current = false;
            setIsTestingSound(false);
            setInputLevel(0);
            setMusicCheckAnswer(null);
        } else failed.push('audio');
        if (onRestoreConfig) {
            try { await onRestoreConfig(previousConfig); } catch { failed.push('screen'); }
        }
        // 親の保持値が書き戻した保存値も含め、最後に元の文字列そのものへ戻す。
        if (!rewindStorage()) failed.push('saved');
        window.dispatchEvent(new Event('preparation-purpose-changed'));
        return failed;
    };

    const finalApply = async () => {
        const music = config.goal === 'music';
        if (!config.input || !config.output || !initialStateReady || operationRef.current || isCheckingConnection || (music && (isVirtualOutput(config.output) || !musicLive))) return;
        operationRef.current = true;
        setIsBusy(true);
        setAudioStartError('');
        setRewindFailed([]);
        if (!music) hasTouchedEngineRef.current = true;
        setState('configuring');
        // 失敗したときに、音声・画面が持つ接続・保存した設定を一体で元へ戻せるよう、始める前の状態を控える。
        const previousConfig = readAudioPreferences();
        const leaving = currentUsage();
        const rewindStorage = snapshotStorage(['vst_host_audio_config', 'vst_host_wizard_done', 'vst_host_setup_goal', 'vst_host_beginner_mode', USAGE_DEVICES_KEY, DISPLAY_PURPOSE_KEY]);
        let engineStarted = false;
        try {
            // 音楽鑑賞は、確かめた音声を止めず、そのまま本番にする。それ以外は、確認の音声を止めてから開始する。
            if (!music && isTestingSound) {
                await audioApi.stop();
                setIsTestingSound(false);
                setInputLevel(0);
            }

            // 入り口によらず、最終的に選んだ目的で入力の用途・記録・表示をそろえる。今の入力が音楽の用途のままでは、用途を明示しない開始は拒まれる。
            const finalGoal = config.goal ?? initialGoal;
            const finalPurpose = finalGoal === 'music' ? 'music' as const : 'voice' as const;
            const directedSource = finalGoal ? { kind: 'device' as const, config: { purpose: finalPurpose } } : undefined;
            // 使い道の切り替えか音楽鑑賞のとき、または今のホームの表示と食い違うときだけ、記録と表示を決める。声のまま使い続ける通常の再設定は触らない。
            const recordUsage = !!directedSource && (!!initialGoal || finalGoal === 'music' || leaving.display !== finalPurpose);
            // 保存値と画面の保持値へ渡すのは、入力元が変わるときだけ（用途もアプリ入力から機器入力への切り替えも含む）。
            // 省くと画面の保持値は旧い入力元を引き継ぐため、同じ用途のアプリ入力から機器入力へ替えても、旧いまま残る。
            const persistedSource = directedSource && (recordUsage || JSON.stringify(previousConfig?.inputSource ?? deviceInput()) !== JSON.stringify(directedSource)) ? directedSource : undefined;
            let startedConfig: AudioConfig;
            if (music) {
                // 確かめた音声を、開き直さずにそのまま使う。番号・処理設定・保存の書き込みの照合は、最後の commit が Rust の中で行う。
                const confirmed = confirmedRef.current;
                if (!confirmed?.stream_generation || !isOwnAudioRunning() || tracker.state().generation !== confirmed.stream_generation) throw new Error('The checked audio is no longer running');
                startedConfig = confirmed;
            } else {
                startedConfig = await audioApi.start(config.host, config.input.name, config.output.name, undefined, undefined,
                    config.input.id, config.output.id, undefined, initialRouting(), ...(directedSource ? [{ source: directedSource }] : []));
                legacyGenerationRef.current = startedConfig.stream_generation ?? null;
            }
            engineStarted = true;
            const actualConfig = { ...startedConfig, routing: startedConfig.routing ?? initialRouting() };
            if (config.goal === 'music') {
                const expected: Record<string, string> = {
                    vst_host_audio_config: JSON.stringify({ host: config.host, input: config.input.name, output: config.output.name, sampleRate: actualConfig.sample_rate, bufferSize: actualConfig.buffer_size,
                        inputChannels: actualConfig.routing.inputChannels, outputRouting: actualConfig.routing.outputRouting,
                        ...(persistedSource ? { inputSource: persistedSource } : {}) }),
                    vst_host_wizard_done: 'true', vst_host_setup_goal: 'music',
                    ...(panelChoice ? { vst_host_beginner_mode: 'false' } : {}),
                };
                const previous = Object.fromEntries(Object.keys(expected).map(key => [key, localStorage.getItem(key)]));
                try {
                    await onApplyConfig(config.host, config.input.name, config.output.name, actualConfig, ...(persistedSource ? [persistedSource] as const : []));
                    localStorage.setItem('vst_host_setup_goal', 'music');
                    if (panelChoice) saveBeginnerMode(false);
                    if (Object.entries(expected).some(([key, value]) => localStorage.getItem(key) !== value)) throw new Error('Saved setup could not be verified');
                } catch (error) {
                    for (const [key, value] of Object.entries(expected)) {
                        try {
                            if (localStorage.getItem(key) === value) {
                                const prior = previous[key];
                                if (prior === null) localStorage.removeItem(key);
                                else localStorage.setItem(key, prior);
                            }
                        } catch { /* ストレージ自体の障害も完了にせず知らせる */ }
                    }
                    window.dispatchEvent(new Event('preparation-purpose-changed'));
                    throw error;
                }
                window.dispatchEvent(new Event('preparation-purpose-changed'));
            } else {
                await onApplyConfig(config.host, config.input.name, config.output.name, actualConfig, ...(persistedSource ? [persistedSource] as const : []));
                if (config.goal) localStorage.setItem('vst_host_setup_goal', config.goal);
                if (panelChoice) saveBeginnerMode(false);
                window.dispatchEvent(new Event('preparation-purpose-changed'));
            }
            if (directedSource && recordUsage) {
                rememberSetupUsage(directedSource.config.purpose, leaving);
            }
            // 次回起動用の保存設定は、最後に書く。確かめた音声を開き直さず、いま動いている音声の設定をそのまま書く。
            if (music) {
                // 確かめた音声を開き直さず、Rust がロックの中で、番号の照合・処理設定の適用・保存の書き込みを1回の操作で行う。途中で失敗したら、処理設定を戻す。
                const generation = confirmedRef.current?.stream_generation;
                if (!generation || !isOwnAudioRunning()) throw new Error('The checked audio is no longer running');
                await audioApi.commitMusicCheck(generation);
                musicSessionRef.current = false;
            }
            hasTouchedEngineRef.current = false;

            setState('complete');
            // 音楽鑑賞と自分の声を聴くには、受け側（OBS・通話）の文を出さない。
            toast.success(createElement(LocalizedMessage, { id: music || config.goal === 'listening' ? 'wizard.savedToast' : 'guide.copy.254' }));
        } catch (e) {
            setAudioStartError(String(e));
            console.error(e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.255' }));
            // 開始した音声・画面が持つ接続・保存した設定を一体で元へ戻し、戻せなかった対象は画面に出す。
            // 処理設定を戻せなかったときは、Rust がその旨を失敗に添える。画面に示す。
            const processingNotRestored: RewindTarget[] = String(e).includes('処理設定を元へ戻せませんでした') ? ['processing'] : [];
            if (engineStarted) setRewindFailed([...processingNotRestored, ...await rewindSetup({ rewindStorage, previousConfig, explicitSource: true })]);
            else if (processingNotRestored.length) setRewindFailed(processingNotRestored);
            setState('confirmation');
        } finally {
            operationRef.current = false;
            setIsBusy(false);
        }
    };


    const musicCheck = { tracker, arrival: arrivalState, live: musicLive, phase: musicPhase, answer: musicLive ? musicCheckAnswer : null, setAnswer: setMusicCheckAnswer, start: startMusicCheck };
    return { audioStartError, musicCheck, enterConfirmation, rewindFailed, panelChoice, setPanelChoice, isBusy, isCheckingConnection, setIsCheckingConnection,
        initialStateReady, initialStateError, isCloseConfirmOpen, setIsCloseConfirmOpen, handleCloseRequest,
        performClose, state, setState, config, setConfig, savedGoal, availableInputs, availableOutputs,
        isLoadingDevices, isTestingSound, inputLevel, runningInput, loadDevices, handleRescanVirtualDevices,
        asioAvailable, selectHost, selectAsioChannels, selectGoal, confirmInput, selectOutputMode, startSoundTest, stopSoundTest, reselectDevices, finalApply };
}

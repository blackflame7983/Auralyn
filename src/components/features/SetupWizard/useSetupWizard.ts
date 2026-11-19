import { createElement } from 'react';
import { LocalizedMessage } from '@/i18n/LocaleProvider';
import { useState, useEffect, useRef } from 'react';
import { audioApi, type AudioDevice, type AudioStateInfo, type NoiseControlMode } from '../../../api/audio';
import { builtinApi, type BuiltinSnapshot } from '@/api/builtinEffects';
import { saveBeginnerMode } from '../../../hooks/useBeginnerMode';
import { toast } from 'sonner';
import { listen } from '@tauri-apps/api/event';
import { effectiveAsioChannels, isAsioHost, isVirtualOutput, verifiedDefaultOutput, recommendMicrophone, recommendPcAudioInput, sortWizardInputs, type MusicCheckAnswer, type RewindTarget, type WizardConfig, type WizardState, type UserGoal, type SetupWizardModalProps } from './wizardModel';
import type { ChannelRouting } from '@/lib/audioChannelRouting';
import { readAudioPreferences, type AudioPreferences } from '@/lib/audioPreferences';
import { deviceInput } from '@/lib/inputSource';
import { resumableInputSource } from '@/lib/processInputRestore';
import { DISPLAY_PURPOSE_KEY } from '@/lib/displayPurpose';
import { USAGE_DEVICES_KEY } from '@/lib/usageDevices';
import { currentUsage, rememberSetupUsage, snapshotStorage } from '@/lib/usageSwitch';
import { resolveAudioDevice } from '@/lib/audioDevices';

// 音楽鑑賞の入力の用途。確認と、保存して開始するときの両方で明示する。
const MUSIC_DEVICE_SOURCE = { kind: 'device' as const, config: { purpose: 'music' as const } };

// ウィザードの選択・音声操作・開始前状態の復元を描画から分離する。
export function useSetupWizard({ isOpen, onClose, onApplyConfig, onRestoreConfig, onCompleted, initialGoal }: SetupWizardModalProps) {

    const [audioStartError, setAudioStartError] = useState('');
    // 失敗したあと、元へ戻せなかった対象。空なら、音声・画面が持つ接続・保存した設定のすべてを戻せている。
    const [rewindFailed, setRewindFailed] = useState<RewindTarget[]>([]);
    // 選択は、完了後に VST のページを開くかどうか。数値の詳細は VST を選んだときだけ有効にする。
    const [panelChoice, setPanelChoice] = useState(false);
    // 音楽鑑賞の手順4で、聞こえたか・あとで確かめるかを答えるまで、完了へ進めない。手順に入り直すたびに答えを持ち越さない。
    const [musicCheck, setMusicCheck] = useState<MusicCheckAnswer | null>(null);
    // 音の確認を始められなかったこと。保存・開始の失敗（audioStartError だけ）とは、画面の案内を分ける。
    const [soundTestFailed, setSoundTestFailed] = useState(false);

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

    // 動いている音声があれば止める。入力元・用途を変える開始は、動いたままでは拒まれる。止められなければ例外にして、開始しない。
    // エンジンの子プロセスが無いとき、ストリームの状態の取得は拒まれる。先にエンジンの状態を確かめ、無ければ取得しない。
    const stopIfRunning = async () => {
        const state = await audioApi.getAudioState();
        if (!state.is_running || !state.config) return;
        const stream = await audioApi.getAudioStreamState();
        if (stream.running) await audioApi.stop();
    };

    // 開いた時点の音声へ戻す。前の入力元が既定以外だと、入力元を省いた開始は拒まれるので、常に明示する。
    const revertEngine = async (): Promise<boolean> => {
        const init = initialStateRef.current;
        if (!init) return true;
        try {
            if (init.is_running && init.config) {
                const saved = init.config.input_source ?? deviceInput();
                // アプリの音声は、いま起動しているアプリの候補を引き直さないと再開できない。見つからなければ、戻せなかったとして扱う。
                const source = saved && await resumableInputSource(saved);
                if (source === null) throw new Error('The original app is not running');
                await stopIfRunning();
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
            } else {
                await audioApi.stop();
                toast.info(createElement(LocalizedMessage, { id: 'guide.copy.242' }));
            }
            return true;
        } catch (e) {
            console.error("Failed to revert audio state", e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.243' }));
            return false;
        }
    };

    const performClose = async (next = onClose) => {
        if (operationRef.current || isCheckingConnection) return;
        operationRef.current = true;
        setIsBusy(true);

        // Revert if needed
        if (hasTouchedEngineRef.current && initialStateRef.current && !await revertEngine()) {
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
            setRunningInput(null);
            setMusicCheck(null);
            setSoundTestFailed(false);
            hasTouchedEngineRef.current = false;
            initialStateRef.current = null;
        }
        return () => { active = false; devicesRequestRef.current += 1; };
    }, [isOpen, initialGoal]);

    // 音声が止まったことの通知。確認の続きを画面に残さない。
    useEffect(() => {
        if (!isOpen) return;

        // 自分の停止・開始の途中の通知は、その操作が結果を決める。外から止まったときだけ、確認を止める。
        const errorListeners = ['audio-error', 'audio-stream-error', 'audio-stopped'].map(name => listen(name, () => { if (!operationRef.current) endSoundTest(); }));

        return () => {
            errorListeners.forEach(promise => { void promise.then(unlisten => unlisten()); });
        };
    }, [isOpen]);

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

    /** 確認の音声が終わった。届いたことに基づく答え（聞こえる・聞こえない）は消す。「あとで確かめる」は届くことを前提にしないので残す。 */
    const endSoundTest = () => {
        setIsTestingSound(false);
        setMusicCheck(answer => answer === 'later' ? answer : null);
    };

    // announce=false は、利用者が押していない自動の開始。音楽鑑賞の確認では、画面の状態表示で足りるので通知しない。
    const startSoundTest = async (announce = true) => {
        if (!config.input || !config.output || !initialStateReady || operationRef.current) return false;
        if (isTestingSound) return true;
        operationRef.current = true;
        setIsBusy(true);
        setAudioStartError('');
        setSoundTestFailed(false);
        hasTouchedEngineRef.current = true;
        try {
            // 動いている音声は先に止める。入力元は用途ごとに明示し、前の入力元が既定以外でも拒まれないようにする。
            // 確認のための開始なので、次回起動用の保存設定は書き換えない。
            await stopIfRunning();
            await audioApi.start(config.host, config.input.name, config.output.name, undefined, undefined,
                config.input.id, config.output.id, undefined, initialRouting(), { source: config.goal === 'music' ? MUSIC_DEVICE_SOURCE : deviceInput() }, false);
            setIsTestingSound(true);
            setRunningInput(config.input.name);
            if (config.goal !== 'music') toast.success(createElement(LocalizedMessage, { id: 'guide.copy.251' }));
            else if (announce) toast.success(createElement(LocalizedMessage, { id: 'wizard.musicStartedToast' }));
            return true;
        } catch (e) {
            setAudioStartError(String(e));
            setSoundTestFailed(true);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.252' }));
            console.error(e);
            endSoundTest();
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
            await audioApi.stop();
            endSoundTest();
            setRunningInput(null);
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
        if (hasTouchedEngineRef.current && !await stopSoundTest()) return;
        setMusicCheck(null);
        setSoundTestFailed(false);
        setState(target);
    };

    /** 確認の手順へ進む。音楽鑑賞は、音が届くのを待つために音声を始める。配信・通話と自分の声を聴くは、利用者が確認を始める。 */
    const enterConfirmation = () => {
        setMusicCheck(null);
        setSoundTestFailed(false);
        setState('confirmation');
        if (config.goal === 'music') void startSoundTest(false);
    };

    const rewindSetup = async ({ rewindStorage, previousConfig }: { rewindStorage: () => boolean; previousConfig: AudioPreferences | null }): Promise<RewindTarget[]> => {
        const failed: RewindTarget[] = [];
        if (await revertEngine()) {
            hasTouchedEngineRef.current = false;
            endSoundTest();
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
        if (!config.input || !config.output || !initialStateReady || operationRef.current || isCheckingConnection || (config.goal === 'music' && isVirtualOutput(config.output))) return;
        operationRef.current = true;
        setIsBusy(true);
        setAudioStartError('');
        setSoundTestFailed(false);
        setRewindFailed([]);
        hasTouchedEngineRef.current = true;
        setState('configuring');
        // 失敗したときに、音声・画面が持つ接続・保存した設定を一体で元へ戻せるよう、始める前の状態を控える。
        const previousConfig = readAudioPreferences();
        const leaving = currentUsage();
        const rewindStorage = snapshotStorage(['vst_host_audio_config', 'vst_host_wizard_done', 'vst_host_setup_goal', 'vst_host_beginner_mode', USAGE_DEVICES_KEY, DISPLAY_PURPOSE_KEY]);
        let engineStarted = false;
        try {
            // 確認の音声や、開いた時点で動いていた音声を止めてから、保存して開始する。動いたままだと、入力元・用途の変更は拒まれる。
            await stopIfRunning();
            endSoundTest();

            // 入り口によらず、最終的に選んだ目的で入力の用途・記録・表示をそろえる。今の入力が音楽の用途のままでは、用途を明示しない開始は拒まれる。
            const finalGoal = config.goal ?? initialGoal;
            const finalPurpose = finalGoal === 'music' ? 'music' as const : 'voice' as const;
            const directedSource = finalGoal ? { kind: 'device' as const, config: { purpose: finalPurpose } } : undefined;
            // 使い道の切り替えか音楽鑑賞のとき、または今のホームの表示と食い違うときだけ、記録と表示を決める。声のまま使い続ける通常の再設定は触らない。
            const recordUsage = !!directedSource && (!!initialGoal || finalGoal === 'music' || leaving.display !== finalPurpose);
            // 保存値と画面の保持値へ渡すのは、入力元が変わるときだけ（用途もアプリ入力から機器入力への切り替えも含む）。
            // 省くと画面の保持値は旧い入力元を引き継ぐため、同じ用途のアプリ入力から機器入力へ替えても、旧いまま残る。
            const persistedSource = directedSource && (recordUsage || JSON.stringify(previousConfig?.inputSource ?? deviceInput()) !== JSON.stringify(directedSource)) ? directedSource : undefined;
            const startedConfig = await audioApi.start(config.host, config.input.name, config.output.name, undefined, undefined,
                config.input.id, config.output.id, undefined, initialRouting(), ...(directedSource ? [{ source: directedSource }] : []));
            engineStarted = true;
            const actualConfig = { ...startedConfig, routing: startedConfig.routing ?? initialRouting() };
            if (config.goal === 'music') {
                const stats = await audioApi.getEngineRuntimeStats();
                const mode = stats.noiseReductionMode;
                if (!['low', 'high', 'smart', 'venue'].includes(mode) || !Number.isFinite(stats.noiseControlStrength) || typeof stats.noiseVoiceGuard !== 'boolean') throw new Error('Noise control state unavailable');
                const before = await builtinApi.request({ action: 'snapshot' });
                const musicConfig = { ...before.config, active: false, reverb: before.config.reverb ? { ...before.config.reverb, enabled: false } : before.config.reverb };
                let applied: BuiltinSnapshot | null = null;
                if (before.config.active || before.config.reverb?.enabled) applied = await builtinApi.request({ action: 'apply', epoch: before.epoch, expectedRevision: before.revision, config: musicConfig });
                try {
                    await audioApi.setNoiseControlConfig({ active: false, mode: mode as NoiseControlMode, strength: stats.noiseControlStrength, voiceGuard: stats.noiseVoiceGuard });
                } catch (error) {
                    if (applied?.undoToken) {
                        try { await builtinApi.request({ action: 'undo', epoch: applied.epoch, expectedRevision: applied.revision, undoToken: applied.undoToken }); } catch { /* 並行編集や状態不明では上書きしない */ }
                    }
                    throw error;
                }
                const [confirmedNoise, confirmedBuiltin] = await Promise.all([
                    audioApi.getEngineRuntimeStats(), builtinApi.request({ action: 'snapshot' }),
                ]);
                if (confirmedNoise.latencyMetadata?.streamRunning !== true || confirmedNoise.noiseReductionEnabled !== false || confirmedNoise.noiseReductionMode !== mode
                    || confirmedNoise.noiseControlStrength !== stats.noiseControlStrength || confirmedNoise.noiseVoiceGuard !== stats.noiseVoiceGuard
                    || confirmedBuiltin.epoch !== before.epoch || confirmedBuiltin.pending || confirmedBuiltin.error
                    || confirmedBuiltin.revision !== confirmedBuiltin.appliedRevision || confirmedBuiltin.config.active !== false
                    || JSON.stringify(confirmedBuiltin.config) !== JSON.stringify(musicConfig)) {
                    throw new Error('Music processing settings could not be confirmed');
                }
            }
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
            hasTouchedEngineRef.current = false;

            setState('complete');
            // 音楽鑑賞と自分の声を聴くには、受け側（OBS・通話）の文を出さない。
            toast.success(createElement(LocalizedMessage, { id: config.goal === 'music' || config.goal === 'listening' ? 'wizard.savedToast' : 'guide.copy.254' }));
        } catch (e) {
            setAudioStartError(String(e));
            console.error(e);
            toast.error(createElement(LocalizedMessage, { id: 'guide.copy.255' }));
            // 開始した音声・画面が持つ接続・保存した設定を一体で元へ戻し、戻せなかった対象は画面に出す。
            if (engineStarted) setRewindFailed(await rewindSetup({ rewindStorage, previousConfig }));
            setState('confirmation');
        } finally {
            operationRef.current = false;
            setIsBusy(false);
        }
    };


    return { audioStartError, soundTestFailed, musicCheck, setMusicCheck, enterConfirmation, rewindFailed, panelChoice, setPanelChoice, isBusy, isCheckingConnection, setIsCheckingConnection,
        initialStateReady, initialStateError, isCloseConfirmOpen, setIsCloseConfirmOpen, handleCloseRequest,
        performClose, state, setState, config, setConfig, savedGoal, availableInputs, availableOutputs,
        isLoadingDevices, isTestingSound, runningInput, loadDevices, handleRescanVirtualDevices,
        asioAvailable, selectHost, selectAsioChannels, selectGoal, confirmInput, selectOutputMode, startSoundTest, stopSoundTest, reselectDevices, finalApply };
}

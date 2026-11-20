import type { AudioConfig, AudioDevice, AudioStateInfo } from '../../../api/audio';
import { isPlaybackInput } from '@/lib/audioDevices';
import { cablePlaybackName } from '@/lib/audioRouting';
import type { InputSource } from '@/lib/inputSource';
import type { AudioPreferences } from '@/lib/audioPreferences';

export const isVirtualOutput = (device: AudioDevice) => /cable|voicemeeter/i.test(device.name);

export const isGenericAsioDriver = (name: string) => /realtek\s*asio|asio4all|flexasio|generic\s+low\s+latency(?:\s+asio)?(?:\s+driver)?|asio2wasapi|voicemeeter/i.test(name);

// 専用driverを先に示し、各グループ内の順序と元の一覧を保つ。
export const sortWizardInputs = (inputs: AudioDevice[], host: string): AudioDevice[] => isAsioHost(host)
    ? [...inputs].sort((a, b) => Number(isGenericAsioDriver(a.name)) - Number(isGenericAsioDriver(b.name)))
    : inputs;

// 「Windows既定」では名前による推測や先頭候補への代替を行わない。
export const verifiedDefaultOutput = (devices: AudioDevice[]): AudioDevice | null => {
    const defaults = devices.filter(device => device.is_default && !isVirtualOutput(device));
    return defaults.length === 1 ? defaults[0] : null;
};

/** 再生音の取り込みを除外し、マイクと分かる入力を優先する。 */
export const recommendMicrophone = (inputs: AudioDevice[]): AudioDevice | null => {
    if (inputs.length && inputs.every(device => isAsioHost(device.host))) {
        const dedicated = inputs.filter(device => !isGenericAsioDriver(device.name));
        if (dedicated.length) return dedicated.length === 1 ? dedicated[0] : null;
    }
    const candidates = inputs.filter(d => !isPlaybackInput(d.name));
    const microphones = candidates.filter(d => /microphone|\bmic\b|マイク|headset|ヘッドセット/i.test(d.name));
    const choices = microphones.length ? microphones : candidates;
    return choices.length === 1 ? choices[0] : null;
};

/**
 * 音楽鑑賞のPCの音として自動で選ぶ入力。名前の対応が既知の仮想ケーブルの録音側（CABLE Output など）を先に探し、
 * 複数あれば標準の組（CABLE Output）だけを選ぶ。既知の組が無いときは、仮想入力が1つの場合だけ選ぶ。決められなければ選ばない。
 */
export const recommendPcAudioInput = (inputs: AudioDevice[]): AudioDevice | null => {
    const known = inputs.filter(device => cablePlaybackName(device.name) !== null);
    if (known.length) {
        const standard = known.filter(device => cablePlaybackName(device.name) === 'CABLE Input');
        return known.length === 1 ? known[0] : standard.length === 1 ? standard[0] : null;
    }
    const virtual = inputs.filter(isVirtualOutput);
    return virtual.length === 1 ? virtual[0] : null;
};

export interface SetupWizardModalProps {
    isOpen: boolean;
    onClose: () => void;
    onSkip?: () => void;
    onApplyConfig: (host: string, input: string, output: string, actualConfig: AudioConfig, inputSource?: InputSource) => void | Promise<void>;
    /** 適用に失敗したとき、onApplyConfig で更新した画面の保持値を元の接続へ戻す。null は、設定が無かった（初回の）状態へ戻す。 */
    onRestoreConfig?: (previous: AudioPreferences | null) => void | Promise<void>;
    onOpenVoiceCheck?: () => void;
    onOpenSettings?: () => void;
    onOpenTroubleshoot?: () => void;
    /** セットアップを終えて閉じるとき、VST を選んでいれば true。 */
    onCompleted?: (openVstPage: boolean) => void;
    /** 使い道の初回だけ、目的を決めた状態で入力の手順から開く。 */
    initialGoal?: UserGoal;
}

/** 適用に失敗したあと、元へ戻す対象。音声の接続・画面が持つ接続・保存した設定。 */
export type RewindTarget = 'audio' | 'screen' | 'saved';

export type WizardState = 'welcome' | 'usage_selection' | 'input_selection' | 'output_selection' | 'confirmation' | 'configuring' | 'complete';
/** 音楽鑑賞の手順4の答え。聞こえた・聞こえない・あとで確かめる。 */
export type MusicCheckAnswer = 'heard' | 'not-heard' | 'later';
/**
 * 音楽鑑賞の確認の音声が動いていないときの理由。idle は始める前、starting は開始中、
 * consent は別の用途の音声が動いていて、利用者が止めてよいと操作するのを待っている、failed は開始できなかった。
 * 動いている間と終わったあとは、確認の音声の状態（ArrivalState）で決める。
 */
export type MusicCheckPhase = 'idle' | 'starting' | 'consent' | 'failed';
/** 音楽鑑賞の入力の用途。確認の開始と、保存して開始するときの本番が、同じ入力元で動く。 */
export const MUSIC_DEVICE_SOURCE: InputSource = { kind: 'device', config: { purpose: 'music' } };
export type UserGoal = 'obs' | 'discord' | 'listening' | 'music' | 'other';

export interface WizardConfig {
    goal: UserGoal | null;
    host: string;
    input: AudioDevice | null;
    output: AudioDevice | null;
    outputMode: 'default' | 'monitor' | 'broadcast';
    /** ASIO では入力と出力が同じ機器になるため、使うチャンネルの組を選ぶ（#291）。 */
    asioChannels?: { input: [number, number]; output: [number, number] };
}

export const isAsioHost = (host: string) => host.toLowerCase() === 'asio';

type Pair = [number, number];
/** ASIO 機器のチャンネルを2つずつの組で出す。端数の最後の1本は、同じチャンネルの組（モノラル）にする（#291）。 */
export const asioChannelPairs = (count: number): Pair[] => count <= 0 ? [[0, 1]]
    : Array.from({ length: Math.ceil(count / 2) }, (_, index): Pair => [index * 2, Math.min(index * 2 + 1, count - 1)]);
/** 選んだ組が今の機器に無ければ、最初の組を使う。機器を替えた・チャンネルが減った場合に範囲外で開始しない。 */
const fitPair = (pair: Pair | undefined, count: number): Pair => {
    const pairs = asioChannelPairs(count);
    return pairs.find(candidate => !!pair && candidate[0] === pair[0] && candidate[1] === pair[1]) ?? pairs[0];
};
export const effectiveAsioChannels = (config: Pick<WizardConfig, 'asioChannels' | 'input' | 'output'>) => ({
    input: fitPair(config.asioChannels?.input, config.input?.channels ?? 0),
    output: fitPair(config.asioChannels?.output, config.output?.channels ?? 0),
});

/** エンジンが動かしている音声が、確認で選んだ接続と同じ入力元・機器か。保存の時点で、確かめた音声をそのまま本番にしてよいかを決める。 */
export const isConfirmedAudio = (state: AudioStateInfo, expected: { host: string; input: AudioDevice; output: AudioDevice }): boolean => {
    const running = state.config;
    return state.is_running && !!running
        && running.host.toLowerCase() === expected.host.toLowerCase()
        && running.input === expected.input.name && running.output === expected.output.name
        && (expected.input.id === undefined || running.input_id === expected.input.id)
        && (expected.output.id === undefined || running.output_id === expected.output.id)
        && JSON.stringify(running.input_source) === JSON.stringify(MUSIC_DEVICE_SOURCE);
};

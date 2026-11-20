import { Field } from '@/components/ui/Field';
import { Select } from '@/components/ui/Select';
import { Button } from '@/components/ui/button';
import { InfoPopover } from '@/components/ui/InfoPopover';
import { renderNotice } from '@/components/features/AudioSettings/settingsNotice';
import { useLoudnessCheck } from '@/hooks/useLoudnessCheck';
import { useMessages } from '@/i18n/LocaleProvider';
import { AutoGainDialog } from './AutoGainDialog';
import { verdictLabel } from './loudnessVerdict';

export function LoudnessCheck({
    running,
    stateKnown = true,
    enabled = true,
    onVoiceCheck,
    request, onStateChange, onClose, music = false,
}: {
    running: boolean;
    stateKnown?: boolean;
    music?: boolean;
    enabled?: boolean;
    onVoiceCheck: () => void;
    request?: { id: number; action: 'start' | 'stop' };
    onStateChange?: (state: { active: boolean; busy: boolean; stopUnconfirmed: boolean }) => void;
    onClose?: () => void;
}) {
    const t = useMessages();
    const {
        autoGainOpen,
        setAutoGainOpen,
        available,
        active,
        busy,
        target,
        setTarget,
        reading,
        verdict,
        error,
        stale,
        stopUnconfirmed,
        heading,
        clear,
        toggle,
    } = useLoudnessCheck({
        running,
        stateKnown,
        enabled,
        music,
        request,
        onStateChange,
    });
    const message = stopUnconfirmed
        ? t('loudness.stopUnconfirmed')
        : busy
          ? t(active ? 'loudness.stopping' : 'loudness.starting')
          : !running
            ? stateKnown
              ? t('loudness.audioStopped')
              : t('loudness.audioUnknown')
            : !available && !active
              ? t('loudness.paused')
              : !active
                ? t('loudness.stopped')
                : stale
                  ? t('loudness.invalidData')
                  : reading && !reading.supported
                    ? t('loudness.unsupportedRate')
                    : music && reading?.ready && !reading.silent
                      ? t((reading.true_peak_dbtp ?? -Infinity) > -1 ? 'music.peakWarning' : 'music.readingsReady')
                    : !music && verdict
                      ? t(verdictLabel[verdict])
                      : reading?.silent
                        ? t('loudness.quietSignal')
                        : t(music ? 'music.measuring' : 'loudness.measuring');
    const good = !music && verdict === 'good' && active && !stale;
    // アンマウントせず停止を確認し、停止失敗時の再試行だけは隠さない。
    if (!enabled && !active && !busy && !stopUnconfirmed) return null;

    return (
        <section
            aria-label={t('shell.loudness')}
            className="mb-4 rounded-card border border-border bg-card p-4 space-y-2"
        >
            <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                    <div className="flex items-center gap-1"><h2 ref={heading} tabIndex={-1} className="text-ui-support font-semibold">{t('shell.loudness')}</h2><InfoPopover label={t('info.loudness')}>{t('loudness.scope')}</InfoPopover></div>
                    <p
                        role="status"
                        className={`text-lg font-bold ${good ? 'text-success' : active ? 'text-warning' : 'text-muted-foreground'}`}
                    >
                        {message}
                    </p>
                </div>
                <div className="flex flex-wrap gap-2">
                <Button variant="outline" size="sm"
                    onClick={() => void toggle()}
                    disabled={busy || (!active && (!running || !available || !stateKnown))}

                >
                    {busy
                        ? t('loudness.switching')
                        : stopUnconfirmed
                          ? t('loudness.retryStop')
                          : active
                            ? t('loudness.stop')
                            : t('loudness.measure')}
                </Button>
                <Button variant="outline" size="sm" hidden={music}
                    disabled={!running || !available || busy || music} onClick={() => setAutoGainOpen(true)}>{t('loudness.openAutoGain')}</Button>
                {onClose && <Button variant="outline" size="sm" type="button" onClick={onClose} disabled={busy} >{t('loudness.hide')}</Button>}
                </div>
            </div>
            {autoGainOpen && available && running && <AutoGainDialog onClose={() => setAutoGainOpen(false)} />}
            {active && reading && (
                <details open={music} className="text-ui-support text-muted-foreground"><summary className="cursor-pointer">{t('structure.measurements')}</summary><p className="text-ui-support text-muted-foreground font-mono">
                    {t('loudness.reading', { lufs: reading.short_term_lufs?.toFixed(1) ?? '—', peak: reading.true_peak_dbtp?.toFixed(1) ?? '—' })}
                </p></details>
            )}
            {error && (
                <p role="alert" className="text-ui-support text-warning">
                    {renderNotice(t, error)}
                </p>
            )}
            <details className="text-ui-support text-muted-foreground">
                <summary className="cursor-pointer">{t('loudness.measurementDetails')}</summary>
                <div className="mt-2 space-y-2">
                    <p>{t('loudness.includesPreview')}</p>
                    {!music && <label className="flex flex-wrap items-center gap-2">
                        {t('loudness.targetLabel')}<Field label={null}><Select
                            aria-label={t('loudness.targetLabel')}
                            value={target}
                            onChange={(e) => {
                                setTarget(Number(e.target.value));
                                clear();
                            }}

                        >
                            {[-26, -23, -20, -17, -14].map((v) => (
                                <option key={v} value={v}>
                                    {v} LUFS
                                </option>
                            ))}
                        </Select></Field>
                    </label>}
                    {!music && <p>{t('loudness.targetReference')}</p>}
                    {music && <p>{t('music.measurementScope')}</p>}
                    <p>
                        {t('loudness.measurementLimitations')}</p>
                    <button hidden={music} className="underline underline-offset-2" onClick={onVoiceCheck}>
                        {t('loudness.openVoiceCheck')}</button>
                </div>
            </details>
        </section>
    );
}

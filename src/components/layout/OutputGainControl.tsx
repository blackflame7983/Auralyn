import { MdVolumeOff, MdVolumeUp } from 'react-icons/md';
import { Slider } from '@/components/ui/slider';
import { delay } from '@/hooks/internal/schedule';
import { useOutputGainControl } from '@/hooks/useOutputGainControl';
import { useMessages } from '@/i18n/LocaleProvider';

export function focusOutputGain() {
  const target = document.querySelector<HTMLElement>('#master-output-gain [role="slider"]');
  if (!target) return;
  target.focus();
  target.dataset.attention = '';
  delay(1200, () => { delete target.dataset.attention; });
}

export function OutputGainControl() {
  const t = useMessages();
  const {
    outputGain,
    gainError,
    gainMessage,
    handleOutputGainChange,
  } = useOutputGainControl();

  return <div className="flex min-w-0 shrink-0 flex-col gap-1.5">
    <div className="flex min-w-0 items-center gap-2">
      {outputGain === 0 ? <MdVolumeOff aria-hidden="true" className="w-4 h-4 text-warning flex-shrink-0" /> : <MdVolumeUp aria-hidden="true" className="w-4 h-4 text-muted-foreground flex-shrink-0" />}
      <span aria-hidden="true" className="min-w-0 flex-1 text-ui-control font-medium text-muted-foreground">{t('master.outputGain')}</span>
      <span className="w-[6ch] min-w-[6ch] shrink-0 whitespace-nowrap text-right text-ui-support font-mono tabular-nums text-muted-foreground">
        {Math.round(outputGain * 10) / 10}%
      </span>
    </div>
    <Slider
      id="master-output-gain"
      aria-label={t('master.outputGain')}
      aria-valuetext={`${outputGain}%`}
      value={[outputGain]}
      onValueChange={handleOutputGainChange}
      min={0}
      max={200}
      step={1}
      className="w-full"
      onDoubleClick={() => handleOutputGainChange([100])}
    />
    {gainMessage && <div className="flex min-w-0 flex-col items-start gap-2">
      <span role="alert" className="min-w-0 whitespace-normal break-words text-ui-support leading-4 text-warning" title={gainMessage}>{t('master.gainUnknown')}</span>
      <button type="button" onClick={() => handleOutputGainChange([gainError?.requestedGain ?? outputGain])} className="rounded-control border border-border px-3 py-1.5 text-ui-support">{t('common.retry')}</button>
    </div>}
  </div>;
}

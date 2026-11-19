import { useEffect, useState } from 'react';
import { useMeterLevels } from '@/hooks/useMeterLevels';
import { isSoundArriving } from '@/lib/model/meter';

/**
 * 音楽鑑賞の確認で、再生元から音が届いたか。
 * アプリ共通のメーターは、確認の前から動いていた音声の受信中が残り、更新も遅れる。ここでは共有せず、
 * 確認の音声が始まってから（armed）の入力だけを自分で購読し、始まった時点と通知で「待っている」へ戻す。
 * 一度届いたら、曲の合間の無音で戻さない。確認が止まったら、届いたことを消す。
 */
export function useSoundArrival(armed: boolean) {
    const reading = useMeterLevels({ running: armed, type: 'input' });
    const [arrived, setArrived] = useState(false);
    const arriving = armed && isSoundArriving(reading.state);
    useEffect(() => {
        if (!armed) setArrived(false);
        else if (arriving) setArrived(true);
    }, [armed, arriving]);
    return { reading, arrived: armed && arrived };
}

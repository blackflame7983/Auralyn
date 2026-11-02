import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { obsOutputApi, type ObsOutputState, type ObsOutputStatus } from '@/api/obsOutput';
import { audioApi } from '@/api/audio';
import { useMessages } from '@/i18n/LocaleProvider';
import type { MessageKey } from '@/i18n/messages';
import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';

const stateMessages: Record<ObsOutputState, MessageKey> = {
    unsupported: 'obsOutput.unsupported',
    disabled: 'obsOutput.disabled',
    waiting: 'obsOutput.waiting',
    sending: 'obsOutput.sending',
    quiet: 'obsOutput.quiet',
    error: 'obsOutput.errorState',
};

function validStatus(status: ObsOutputStatus | null | undefined): status is ObsOutputStatus {
    if (!status || typeof status.supported !== 'boolean') return false;
    if (!status.supported) return true;
    return status.config?.schemaVersion === 1 && typeof status.config.enabled === 'boolean'
        && typeof status.config.endpoint === 'string' && typeof status.editable === 'boolean'
        && Object.prototype.hasOwnProperty.call(stateMessages, status.state);
}

export function ObsPcmOutputSettings() {
    const t = useMessages();
    const id = useId();
    const input = useRef<HTMLInputElement>(null);
    const toggle = useRef<HTMLButtonElement>(null);
    const stopButton = useRef<HTMLButtonElement>(null);
    const retryReadButton = useRef<HTMLButtonElement>(null);
    const restoreStopFocus = useRef(false);
    const active = useRef(false);
    const sequence = useRef(0);
    const reading = useRef<number | null>(null);
    const saving = useRef(false);
    const unavailable = useRef(false);
    const [status, setStatus] = useState<ObsOutputStatus | null>(null);
    const [loading, setLoading] = useState(true);
    const [busy, setBusy] = useState(false);
    const [readError, setReadError] = useState(false);
    const [retryEnabled, setRetryEnabled] = useState<boolean | null>(null);
    const [copyFeedback, setCopyFeedback] = useState<'copied' | 'failed' | null>(null);
    const [stopConfirmOpen, setStopConfirmOpen] = useState(false);
    const [stopError, setStopError] = useState(false);

    useEffect(() => { setCopyFeedback(null); }, [status?.config.endpoint]);
    useEffect(() => {
        if (busy || !restoreStopFocus.current) return;
        const target = readError ? retryReadButton.current : status?.editable ? toggle.current : stopButton.current;
        if (target && !target.disabled) {
            target.focus();
            if (document.activeElement === target) restoreStopFocus.current = false;
        }
    }, [busy, readError, status, stopError]);

    const refresh = useCallback(async () => {
        if (!active.current || reading.current !== null || saving.current || document.hidden || unavailable.current) return;
        const ticket = ++sequence.current;
        reading.current = ticket;
        try {
            const next = await obsOutputApi.request();
            if (!active.current || ticket !== sequence.current || document.hidden) return;
            if (!validStatus(next)) throw new Error('Invalid OBS output status');
            unavailable.current = !next.supported;
            setStatus(next);
            setReadError(false);
        } catch {
            if (active.current && ticket === sequence.current) setReadError(true);
        } finally {
            if (reading.current === ticket) reading.current = null;
            if (active.current && ticket === sequence.current) setLoading(false);
        }
    }, []);

    useEffect(() => {
        active.current = true;
        void refresh();
        const timer = window.setInterval(() => void refresh(), 1000);
        const visibilityChanged = () => { if (!document.hidden) void refresh(); };
        document.addEventListener('visibilitychange', visibilityChanged);
        return () => {
            active.current = false;
            sequence.current++;
            reading.current = null;
            window.clearInterval(timer);
            document.removeEventListener('visibilitychange', visibilityChanged);
        };
    }, [refresh]);

    const save = async (enabled: boolean) => {
        if (!status || !status.editable || saving.current || readError) return;
        saving.current = true;
        const ticket = ++sequence.current;
        reading.current = null;
        setBusy(true);
        setRetryEnabled(null);
        try {
            const next = await obsOutputApi.request({ ...status.config, enabled });
            if (active.current && ticket === sequence.current) {
                if (!validStatus(next)) throw new Error('Invalid OBS output status');
                setStatus(next);
                setReadError(false);
            }
        } catch {
            if (active.current && ticket === sequence.current) setRetryEnabled(enabled);
        } finally {
            saving.current = false;
            if (active.current && ticket === sequence.current) setBusy(false);
        }
    };

    const copy = async () => {
        if (!status) return;
        setCopyFeedback(null);
        try {
            if (!navigator.clipboard?.writeText) throw new Error('Clipboard unavailable');
            await navigator.clipboard.writeText(status.config.endpoint);
            if (active.current) setCopyFeedback('copied');
        } catch {
            if (!active.current) return;
            input.current?.focus();
            input.current?.select();
            setCopyFeedback('failed');
        }
    };

    const stopAudio = async () => {
        setStopConfirmOpen(false);
        if (!status || status.editable || saving.current || readError) return;
        saving.current = true;
        const ticket = ++sequence.current;
        reading.current = null;
        let stopped = false;
        restoreStopFocus.current = true;
        setStopError(false);
        setBusy(true);
        try {
            await audioApi.stop();
            stopped = true;
            if (!active.current || ticket !== sequence.current) return;
            const next = await obsOutputApi.request();
            if (!active.current || ticket !== sequence.current) return;
            if (!validStatus(next)) throw new Error('Invalid OBS output status');
            unavailable.current = !next.supported;
            setStatus(next);
            setReadError(false);
            setRetryEnabled(null);
        } catch {
            if (active.current && ticket === sequence.current) {
                if (stopped) setReadError(true);
                else setStopError(true);
            }
        } finally {
            saving.current = false;
            if (active.current && ticket === sequence.current) setBusy(false);
        }
    };

    if (status && !status.supported) return null;
    return (
        <section aria-labelledby={`${id}-title`} className="rounded-xl border border-border p-4 space-y-3">
            <h3 id={`${id}-title`} className="text-sm font-medium">{t('obsOutput.title')}</h3>
            {loading && !status && <p role="status" className="text-sm text-muted-foreground">{t('obsOutput.loading')}</p>}
            {status && <>
                <p className="text-sm text-muted-foreground">{t('obsOutput.description')}</p>
                <div className="flex flex-wrap items-center gap-3">
                    <Switch
                        ref={toggle}
                        id={`${id}-enabled`}
                        checked={status.config.enabled}
                        disabled={!status.editable || busy || readError}
                        aria-describedby={!status.editable ? `${id}-locked` : undefined}
                        onCheckedChange={value => void save(value)}
                    />
                    <label htmlFor={`${id}-enabled`} className="text-sm">{t('obsOutput.toggle')}</label>
                </div>
                {!status.editable && <p id={`${id}-locked`} className="text-xs text-muted-foreground">{t('obsOutput.locked')}</p>}
                {!status.editable && <Button ref={stopButton} type="button" variant="outline" size="sm" disabled={busy || readError} aria-describedby={`${id}-locked`} onClick={() => setStopConfirmOpen(true)}>{t('obsOutput.stopForSettings')}</Button>}
                {!readError && <p role="status" className="text-sm">{t(stateMessages[status.state])}</p>}
                {status.config.enabled && <p className="text-xs text-muted-foreground">{t('obsOutput.receiverUnverified')}</p>}
                <div className="space-y-1">
                    <label htmlFor={`${id}-endpoint`} className="block text-sm">{t('obsOutput.endpoint')}</label>
                    <div className="flex flex-wrap items-center gap-2">
                        <input ref={input} id={`${id}-endpoint`} readOnly value={status.config.endpoint} className="min-w-0 flex-1 rounded-md border border-input bg-background px-3 py-2 text-sm" />
                        <Button type="button" variant="outline" size="sm" onClick={() => void copy()}>{t('obsOutput.copy')}</Button>
                    </div>
                    {copyFeedback === 'copied' && <p role="status" className="text-xs text-muted-foreground">{t('obsOutput.copied')}</p>}
                    {copyFeedback === 'failed' && <p role="alert" className="text-sm text-destructive-text">{t('obsOutput.copyFailed')}</p>}
                </div>
                <details className="space-y-2">
                    <summary className="cursor-pointer text-sm font-medium">{t('obsOutput.setup')}</summary>
                    <p className="text-sm text-muted-foreground">{t('obsOutput.compatibility')}</p>
                    <ol className="list-decimal space-y-1 pl-5 text-sm">
                        <li>{t('obsOutput.install')}</li>
                        <li>{t('obsOutput.addSource')}</li>
                        <li>{t('obsOutput.matchEndpoint')}</li>
                        <li>{t('obsOutput.checkAudio')}</li>
                    </ol>
                    <p className="text-xs text-muted-foreground">{t('obsOutput.duplicate')}</p>
                </details>
            </>}
            {readError && <div role="alert" className="space-y-2 text-sm text-destructive-text">
                <p>{t('obsOutput.readFailed')}</p>
                <Button ref={retryReadButton} type="button" variant="outline" size="sm" onClick={() => void refresh()}>{t('obsOutput.retryRead')}</Button>
            </div>}
            {stopError && <p role="alert" className="text-sm text-destructive-text">{t('obsOutput.stopFailed')}</p>}
            {retryEnabled !== null && <div role="alert" className="space-y-2 text-sm text-destructive-text">
                <p>{t('obsOutput.saveFailed')}</p>
                <Button type="button" variant="outline" size="sm" disabled={busy || !status?.editable || readError} onClick={() => void save(retryEnabled)}>{t('obsOutput.retrySave')}</Button>
            </div>}
            <ConfirmDialog
                isOpen={stopConfirmOpen}
                title={t('obsOutput.stopForSettings')}
                description={t('obsOutput.stopWarning')}
                confirmLabel={t('obsOutput.stopForSettings')}
                variant="destructive"
                onCancel={() => setStopConfirmOpen(false)}
                onConfirm={() => void stopAudio()}
            />
        </section>
    );
}

import { invoke } from '@tauri-apps/api/core';

export interface ObsOutputConfig {
    schemaVersion: 1;
    enabled: boolean;
    endpoint: string;
}

export type ObsOutputState = 'unsupported' | 'disabled' | 'waiting' | 'sending' | 'quiet' | 'error';

export interface ObsOutputStatus {
    supported: boolean;
    config: ObsOutputConfig;
    state: ObsOutputState;
    editable: boolean;
    error: string | null;
    writeFrame: number;
}

export const obsOutputApi = {
    request: (config: ObsOutputConfig | null = null): Promise<ObsOutputStatus> => invoke('obs_output', { config }),
};

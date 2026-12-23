import { invoke } from '@tauri-apps/api/core';

export function readRecordingLanguage(): string {
  return typeof window === 'undefined' ? 'auto' : window.localStorage.getItem('primaryLanguage')?.trim() || 'auto';
}

// Serialize mount, user edits and start. A slow older IPC cannot overwrite a
// more recent preference after the first microphone callback.
let pending = Promise.resolve();
export function syncRecordingLanguage(language = readRecordingLanguage()): Promise<void> {
  pending = pending.catch(() => undefined).then(() => invoke<void>('set_language_preference', { language }));
  return pending;
}

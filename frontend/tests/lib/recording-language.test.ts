import { afterAll, afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { RecordingService } from '../../src/services/recordingService';
import { readRecordingLanguage, syncRecordingLanguage } from '../../src/services/recordingLanguage';

const core = { ...await import('@tauri-apps/api/core') };
const previous = Object.getOwnPropertyDescriptor(globalThis, 'window');
const service = new RecordingService();
const calls: string[] = [];
let saved: string | null;
let send: () => Promise<void>;

beforeEach(() => {
  calls.length = 0;
  send = async () => {};
  saved = 'zh';
  Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: { localStorage: { getItem: (key: string) => key === 'primaryLanguage' ? saved : null } },
  });
  mock.module('@tauri-apps/api/core', () => ({
    ...core,
    invoke: async (command: string, args?: { language: string }) => {
      if (command === 'set_language_preference') {
        calls.push(String(args?.language));
        await send();
      } else {
        calls.push(command);
      }
    },
  }));
});

afterEach(() => {
  if (previous) Object.defineProperty(globalThis, 'window', previous);
  else Reflect.deleteProperty(globalThis, 'window');
});
afterAll(() => mock.module('@tauri-apps/api/core', () => core));

test('recording reads the saved language on a cold start and defaults to auto', async () => {
  expect(readRecordingLanguage()).toBe('zh');
  await service.startRecording();
  saved = null;
  await service.startRecordingWithDevices(null, null, 'meeting');
  expect(calls).toEqual(['zh', 'start_recording', 'auto', 'start_recording_with_devices_and_meeting']);
});

test('a pending mount preference cannot overtake the latest language or start', async () => {
  const gate = Promise.withResolvers<void>();
  send = () => gate.promise;
  const mount = syncRecordingLanguage('en');
  const start = service.startRecordingWithDevices('mic', null, 'meeting');
  await Promise.resolve();
  await Promise.resolve();
  expect(calls).toEqual(['en']);
  gate.resolve();
  await Promise.all([mount, start]);
  expect(calls).toEqual(['en', 'zh', 'start_recording_with_devices_and_meeting']);
});

test('failed preference sync blocks capture and the next start can recover', async () => {
  send = async () => { throw new Error('IPC failed'); };
  await expect(service.startRecording()).rejects.toThrow('IPC failed');
  expect(calls).toEqual(['zh']);
  send = async () => {};
  await service.startRecording();
  expect(calls).toEqual(['zh', 'zh', 'start_recording']);
});

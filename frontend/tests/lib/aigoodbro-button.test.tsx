import { afterEach, beforeEach, describe, expect, mock, spyOn, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';
import { toast } from 'sonner';
import { AiGoodBroButton } from '../../src/components/MeetingDetails/AiGoodBroButton';

const originalWindow = Object.getOwnPropertyDescriptor(globalThis, 'window');
let renderer: ReactTestRenderer;
const invoke = mock(async (_command: string, _args: unknown) => ({
  launched: false, directory: '/tmp/suite/inbox/test', message: '交接包已保存在本机。',
}));

beforeEach(() => {
  invoke.mockClear();
  Object.defineProperty(globalThis, 'window', {
    configurable: true, value: { __TAURI_INTERNALS__: { invoke } },
  });
});
afterEach(() => {
  act(() => renderer.unmount());
  if (originalWindow) Object.defineProperty(globalThis, 'window', originalWindow);
  else Reflect.deleteProperty(globalThis, 'window');
  mock.restore();
});

async function click(pending = false, prompt?: string) {
  act(() => { renderer = create(<AiGoodBroButton meetingId="m6" pending={pending} customPrompt={prompt} />); });
  await act(async () => { renderer.root.findByType('button').props.onClick(); });
}

describe('本地会议交接', () => {
  test('未保存的校对稿不能交接', async () => {
    const notice = spyOn(toast, 'info').mockReturnValue(1);
    await click(true);
    expect(invoke).not.toHaveBeenCalled();
    expect(notice).toHaveBeenCalledTimes(1);
  });

  test('缺少配套应用时保留可复制的目录', async () => {
    const notice = spyOn(toast, 'info').mockReturnValue(1);
    await click(false, '   ');
    expect(invoke.mock.calls).toEqual([['handoff_meeting_to_aigoodbro', { meetingId: 'm6', customPrompt: null }]]);
    const options = notice.mock.calls[0][1];
    expect(options?.duration).toBe(Infinity);
    expect(options?.action).toMatchObject({ label: '复制目录' });
    expect(options?.description).toMatchObject({ props: { children: '/tmp/suite/inbox/test' } });
  });

  test('配套应用可用时仅发送当前会议编号和用户提示', async () => {
    const success = spyOn(toast, 'success').mockReturnValue(1);
    invoke.mockResolvedValueOnce({ launched: true, message: '请核对预览', directory: '/tmp/suite/inbox/test' });
    await click(false, '  核对进度  ');
    expect(invoke.mock.calls).toEqual([['handoff_meeting_to_aigoodbro', { meetingId: 'm6', customPrompt: '核对进度' }]]);
    expect(success).toHaveBeenCalledWith('请核对预览');
    expect(renderer.root.findByType('button').props.disabled).toBe(false);
  });
});

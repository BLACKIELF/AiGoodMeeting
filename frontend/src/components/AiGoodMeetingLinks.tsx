'use client';

import { useEffect, useRef } from 'react';
import { useRouter } from 'next/navigation';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { toast } from 'sonner';
import { useSidebar } from './Sidebar/SidebarProvider';

type Route = { type: 'open' } | { type: 'record' } | { type: 'meeting'; id: string };

export function AiGoodMeetingLinks() {
  const router = useRouter();
  const { handleRecordingToggle } = useSidebar();
  const start = useRef(handleRecordingToggle);
  start.current = handleRecordingToggle;

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    async function drain() {
      const route = await invoke<Route | null>('take_aigoodmeeting_link');
      if (disposed || !route) return;
      if (route.type === 'meeting') {
        router.push('/meeting-details?id=' + encodeURIComponent(route.id));
      } else if (route.type === 'record') {
        // Any browser can open a URL scheme. Keep microphone consent in the visible app.
        router.push('/');
        if (!(await invoke<boolean>('is_recording')) && !disposed) {
          toast('准备好录制会议了吗？', {
            id: 'meeting-link-record',
            action: { label: '开始录音', onClick: () => start.current() },
          });
        }
      }
    }
    const consume = () => { void drain().catch(() => toast.error('无法打开会议联动，请重试。')); };
    void listen('aigoodmeeting-link', consume).then(stop => {
      if (disposed) { stop(); return; }
      unlisten = stop;
      consume();
    }).catch(() => toast.error('会议联动暂时不可用。'));
    return () => { disposed = true; unlisten?.(); toast.dismiss('meeting-link-record'); };
  }, [router]);
  return null;
}

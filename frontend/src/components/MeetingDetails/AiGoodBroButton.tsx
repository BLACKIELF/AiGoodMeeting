'use client';

import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowUpRight, Loader2 } from 'lucide-react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { toUserMessage } from '@/lib/user-message';

interface Handoff {
  launched: boolean;
  directory: string;
  message: string;
}

export function AiGoodBroButton({ meetingId, pending, customPrompt }: {
  meetingId: string;
  pending?: boolean;
  customPrompt?: string;
}) {
  const [busy, setBusy] = useState(false);

  async function send() {
    if (busy) return;
    if (pending) {
      toast.info('请先保存修改，等待说话人和纪要更新完成。');
      return;
    }
    setBusy(true);
    try {
      const result = await invoke<Handoff>('handoff_meeting_to_aigoodbro', {
        meetingId, customPrompt: customPrompt?.trim() || null,
      });
      if (result.launched) {
        toast.success(result.message);
      } else {
        toast.info(result.message, {
          duration: Infinity,
          description: <span className="select-text break-all">{result.directory}</span>,
          action: {
            label: '复制目录',
            onClick: () => {
              void navigator.clipboard.writeText(result.directory)
                .then(() => toast.success('已复制交接目录'))
                .catch(() => toast.error('请手动复制目录', { description: result.directory }));
            },
          },
        });
      }
    } catch (err) {
      toast.error(toUserMessage(err, '未能生成交接包，请重试。'));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Button type="button" variant="outline" size="sm" onClick={() => void send()}
      className="border-primary/30 text-primary hover:bg-primary/10 cursor-pointer"
      disabled={busy} aria-busy={busy} title="在本机生成交接包，打开 AiGoodBro 预览">
      {busy ? <Loader2 className="animate-spin" /> : <ArrowUpRight />}
      <span>一键交给 AiGoodBro</span>
    </Button>
  );
}

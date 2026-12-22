'use client';

import { invoke } from '@tauri-apps/api/core';
import { ExternalLink } from 'lucide-react';
import { toast } from 'sonner';
import { toUserMessage } from '@/lib/user-message';
import { Button } from './ui/button';

export function SurpriseButton() {
  async function openAiGoodBro() {
    try {
      await invoke('open_aigoodbro');
    } catch (error) {
      toast.error(toUserMessage(error, '请先安装 AiGoodBro 4.0。'));
    }
  }

  return (
    <Button type="button" variant="outline" size="sm" onClick={openAiGoodBro}>
      打开 AiGoodBro
      <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
    </Button>
  );
}

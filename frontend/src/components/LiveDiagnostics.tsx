'use client';

import { memo, useSyncExternalStore } from 'react';
import { listen } from '@tauri-apps/api/event';
import { AudioLines, ChevronDown, TriangleAlert } from 'lucide-react';
import Link from 'next/link';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';

interface Diagnostics {
  engine: string;
  model: string;
  language: string;
  acceleration: string;
  micRms: number;
  systemRms: number;
  mixedRms: number;
  inputWarning: string | null;
  vadState: 'listening' | 'speech' | 'transcribing';
  queueDepth: number;
  segmentsEmitted: number;
  segmentsEmpty: number;
  segmentsRetried: number;
  avgLatencyMs: number;
  lastDropReason: string | null;
}

function subscribeCompact(onChange: () => void) {
  const media = window.matchMedia('(max-height: 679px)');
  media.addEventListener('change', onChange);
  return () => media.removeEventListener('change', onChange);
}

const stages = { listening: '聆听中', speech: '检测到语音', transcribing: '转写中' };

function Level({ name, rms }: { name: string; rms: number }) {
  const db = rms > 0 ? Math.round(20 * Math.log10(rms)) : -Infinity;
  return (
    <div className="grid grid-cols-[3rem_1fr_4.5rem] items-center gap-2">
      <span>{name}</span>
      <div className="h-1.5 overflow-hidden rounded-full bg-muted">
        <div className="h-full rounded-full bg-primary transition-[width] duration-200"
          style={{ width: Math.max(0, Math.min(100, (db + 60) / 0.6)) + '%' }} />
      </div>
      <span className="text-right tabular-nums text-muted-foreground">{db < -60 ? '静音' : db + ' dBFS'}</span>
    </div>
  );
}

// A single session subscription serves only the two meter consumers. On
// unmount, invalidate any late listener registration and clear stale levels.
let latest: Diagnostics | undefined;
const subscribers = new Set<() => void>();
let subscription: Promise<() => void> | undefined;
function subscribe(notify: () => void) {
  subscribers.add(notify);
  if (!subscription) {
    const current = listen<Diagnostics>('transcription-diagnostics', event => {
      if (current !== subscription) return;
      latest = event.payload;
      subscribers.forEach(update => update());
    });
    subscription = current;
  }
  return () => {
    subscribers.delete(notify);
    if (subscribers.size === 0) {
      void subscription?.then(unlisten => unlisten());
      subscription = undefined;
      latest = undefined;
    }
  };
}
const useDiagnostics = () => useSyncExternalStore(subscribe, () => latest, () => undefined);

export const LiveInputBars = memo(function LiveInputBars({ paused }: { paused: boolean }) {
  const data = useDiagnostics();
  return (
    <div aria-hidden="true" className="flex h-7 items-center gap-1 px-1">
      {[data?.micRms, data?.mixedRms, data?.systemRms].map((level, i) =>
        <div key={i} className={`w-1 rounded-full transition-[height] duration-200 ${paused ? 'bg-orange-500/60' : 'bg-destructive'}`}
          style={{ height: paused ? 4 : Math.min(28, 4 + 60 * Math.sqrt(level || 0)) }} />)}
    </div>
  );
});

export const LiveDiagnostics = memo(function LiveDiagnostics({ paused, provider }: { paused: boolean; provider: string }) {
  const data = useDiagnostics();
  const compact = useSyncExternalStore(subscribeCompact,
    () => window.matchMedia('(max-height: 679px)').matches, () => false);
  const mismatch = (data?.engine || provider) === 'parakeet';
  const warning = mismatch ? 'Parakeet v3 仅支持欧洲语言，中文请切换到本地 Whisper。' : data?.inputWarning;
  const stage = paused ? '录音已暂停' : data ? stages[data.vadState] : '正在录音';
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button type="button" aria-label="实时转写诊断" title={warning || '实时转写诊断'}
          className="agb-chip inline-flex min-h-8 max-w-full items-center gap-1.5 rounded-full border border-border bg-muted/60 px-2.5 text-xs font-medium text-foreground hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring">
          <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${paused ? 'bg-amber-500' : 'bg-red-500'}`} />
          {warning && <TriangleAlert className="h-3.5 w-3.5 shrink-0 text-amber-700 dark:text-amber-300" />}
          {mismatch && !paused ? '中文需切换模型' : stage}
          <ChevronDown className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        </button>
      </PopoverTrigger>
      <PopoverContent side={compact ? 'left' : 'bottom'} align={compact ? 'center' : 'end'} collisionPadding={12} sideOffset={8} aria-label="转写诊断详情"
        className="max-h-[var(--radix-popover-content-available-height)] w-[19rem] max-w-[calc(100vw-24px)] space-y-3 overflow-y-auto rounded-2xl border-border bg-popover p-4 text-xs text-popover-foreground shadow-lg">
        <div className="flex items-center justify-between gap-2">
          <span className="flex items-center gap-2 text-sm font-semibold"><AudioLines className="h-4 w-4" />实时转写</span>
          <span className="text-muted-foreground">{stage}</span>
        </div>
        {warning && (
          <div role="status" className="space-y-1 rounded-lg border border-border bg-muted/60 p-2.5 leading-5">
            <p>{warning}</p>
            {mismatch && <Link className="inline-block font-medium underline underline-offset-4" href="/settings?tab=Transcriptionmodels&engine=localWhisper">选择 Whisper 模型</Link>}
          </div>
        )}
        {data ? (
          <>
            <div className="space-y-1 break-words leading-5">
              <p className="font-medium">{data.engine === 'localWhisper' ? 'Whisper' : data.engine} · {data.model || '未加载'}</p>
              <p className="text-muted-foreground">{data.language === 'auto' ? '自动识别' : data.language === 'zh' ? '中文' : data.language} · {data.acceleration}</p>
            </div>
            <div className="space-y-2.5 border-y border-border py-3">
              <Level name="麦克风" rms={data.micRms} />
              <Level name="系统音" rms={data.systemRms} />
              <Level name="混音" rms={data.mixedRms} />
            </div>
            <dl className="grid grid-cols-2 gap-x-4 gap-y-2 tabular-nums">
              {Object.entries({ '已转写': data.segmentsEmitted, '排队中': data.queueDepth, '无结果': data.segmentsEmpty, '已重试': data.segmentsRetried, '平均耗时': data.avgLatencyMs + ' ms' }).map(([key, value]) =>
                <div key={key} className={`flex justify-between gap-2 ${key === '平均耗时' ? 'col-span-2' : ''}`}><dt className="text-muted-foreground">{key}</dt><dd>{value}</dd></div>)}
            </dl>
            {data.lastDropReason && <p className="break-words leading-5 text-muted-foreground">最近跳过 · {data.lastDropReason}</p>}
          </>
        ) : <p className="text-muted-foreground">正在读取音频状态…</p>}
      </PopoverContent>
    </Popover>
  );
});

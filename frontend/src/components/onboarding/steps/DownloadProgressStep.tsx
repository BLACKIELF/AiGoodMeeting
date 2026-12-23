import { toUserMessage } from '@/lib/user-message';
import React, { useEffect, useState, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Mic, Sparkles, Check, Loader2, Download } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { OnboardingContainer } from '../OnboardingContainer';
import { useOnboarding } from '@/contexts/OnboardingContext';
import { toast } from 'sonner';
import { motion, AnimatePresence } from 'framer-motion';
import { getSummaryModelSizeLabel, getSummaryModelSizeMb } from '@/lib/onboarding-summary-model';
import type { ParakeetDownloadProgressEvent } from '@/lib/parakeet';

import { getProviderCommands, hasDownloadingModel } from '@/lib/transcription-model-readiness';
const DOWNLOAD_CARD_LABELS: Record<string, string> = {
  'Transcription Engine': '转写模型',
  'Summary Engine': '纪要模型',
};

type DownloadStatus = 'waiting' | 'downloading' | 'completed' | 'cancelled' | 'error';

interface DownloadState {
  status: DownloadStatus;
  progress: number;
  downloadedMb: number;
  totalMb: number;
  speedMbps: number;
  error?: string;
}

export function DownloadProgressStep() {
  const {
    goNext,
    selectedSummaryModel,
    recommendedSummaryModel,
    setParakeetDownloaded,
    summaryModelDownloaded,
    setSummaryModelDownloaded,
    startBackgroundDownloads,
    completeOnboarding,
  } = useOnboarding();

  const [isMac, setIsMac] = useState(false);

  const [speechModel, setSpeechModel] = useState('');
  const [speechState, setSpeechState] = useState<DownloadState>({
    status: 'waiting', progress: 0, downloadedMb: 0, totalMb: 0, speedMbps: 0,
  });
  const speechReady = speechState.status === 'completed';
  const [attempt, setAttempt] = useState(0);

  // Resolve the same selection used by recording. Re-entering setup must not
  // download a second model or require Parakeet on a Chinese installation.
  useEffect(() => {
    let closed = false;
    const unsubscribers: Array<() => void> = [];
    const register = async <T,>(event: string, handler: (payload: T) => void) => {
      const off = await listen<T>(event, ({ payload }) => { if (!closed) handler(payload); });
      if (closed) off(); else unsubscribers.push(off);
    };
    const fail = (error: unknown) => {
      if (!closed) setSpeechState(prev => ({ ...prev, status: 'error', error: toUserMessage(error, '转写模型准备失败，请重试。') }));
    };
    const prepare = async () => {
      const config = await invoke<{ provider: string; model: string }>('api_get_transcript_config');
      const commands = getProviderCommands(config.provider);
      if (!commands) throw new Error('请在设置中选择本地语音模型。');
      const parakeet = config.provider === 'parakeet';
      const name = config.model;
      const prefix = parakeet ? 'parakeet-' : '';
      await invoke(commands.initialize);
      const inspect = async () => {
        const models = await invoke<Array<{ name: string; size_mb: number; status: unknown }>>(commands.getAvailableModels);
        return models.find(model => model.name === name);
      };
      const markReady = () => {
        if (closed) return;
        if (parakeet) setParakeetDownloaded(true);
        setSpeechState(prev => ({ ...prev, status: 'completed', progress: 100, downloadedMb: prev.totalMb }));
      };
      await register<ParakeetDownloadProgressEvent>(prefix + 'model-download-progress', event => {
        if (event.modelName !== name) return;
        setSpeechState(prev => ({
          ...prev, status: event.status === 'cancelled' ? 'cancelled' : 'downloading',
          progress: event.progress, downloadedMb: event.downloaded_mb ?? prev.totalMb * event.progress / 100,
          totalMb: event.total_mb ?? prev.totalMb, speedMbps: event.speed_mbps ?? 0,
        }));
      });
      await register<{ modelName: string }>(prefix + 'model-download-complete', event => {
        if (event.modelName === name) markReady();
      });
      await register<{ modelName: string; error: string }>(prefix + 'model-download-error', event => {
        if (event.modelName === name) fail(event.error);
      });
      const model = await inspect();
      if (closed) return;
      if (!model) throw new Error('找不到已选择的转写模型。');
      setSpeechModel((parakeet ? 'Parakeet · ' : 'Whisper · ') + name);
      setSpeechState(prev => ({ ...prev, status: 'downloading', totalMb: model.size_mb, progress: 0 }));
      if (model.status === 'Available') return markReady();
      if (hasDownloadingModel([model])) return;
      const command = parakeet ? (attempt ? 'parakeet_retry_download' : 'parakeet_download_model') : 'whisper_download_model';
      await invoke(command, { modelName: name });
      if (!closed && (await inspect())?.status === 'Available') markReady();
    };
    void prepare().catch(fail);
    return () => { closed = true; unsubscribers.forEach(off => off()); };
  }, [attempt, setParakeetDownloaded]);

  const [summaryState, setSummaryState] = useState<DownloadState>({
    status: summaryModelDownloaded ? 'completed' : 'waiting',
    progress: summaryModelDownloaded ? 100 : 0,
    downloadedMb: 0,
    totalMb: 0,
    speedMbps: 0,
  });

  const [isCompleting, setIsCompleting] = useState(false);
  const summaryDownloadStartedRef = useRef(false);
  const retryingSummaryRef = useRef(false);

  const handleRetryDownload = () => {
    setSpeechState(prev => ({ ...prev, status: 'waiting', error: undefined }));
    setAttempt(value => value + 1);
  };

  // Retry summary download handler
  const handleRetrySummaryDownload = async () => {
    // Prevent multiple simultaneous retries
    if (retryingSummaryRef.current) {
      console.log('[DownloadProgressStep] Summary retry already in progress, ignoring');
      return;
    }

    console.log('[DownloadProgressStep] Retrying summary model download');
    retryingSummaryRef.current = true;

    // Reset error state
    setSummaryState((prev) => ({
      ...prev,
      status: 'downloading',
      error: undefined,
      progress: 0,
      downloadedMb: 0,
      totalMb: getSummaryModelSizeMb(selectedSummaryModel || recommendedSummaryModel),
      speedMbps: 0,
    }));

    try {
      // Call download command directly (no retry command exists for built-in AI)
      const modelName = selectedSummaryModel;
      if (!modelName) {
        throw new Error('Summary model recommendation is not ready yet');
      }
      await invoke('builtin_ai_download_model', { modelName });
    } catch (error) {
      console.error('[DownloadProgressStep] Summary retry failed:', error);
      setSummaryState((prev) => ({
        ...prev,
        status: 'error',
        error: toUserMessage(error, '重新下载失败，请检查网络后重试。'),
      }));

      toast.error('纪要模型重新下载失败', {
        description: '请检查网络后重试。',
      });
    } finally {
      // Allow retry again after 2 seconds
      setTimeout(() => {
        retryingSummaryRef.current = false;
      }, 2000);
    }
  };

  // Detect platform on mount
  useEffect(() => {
    const checkPlatform = async () => {
      try {
        const { platform } = await import('@tauri-apps/plugin-os');
        setIsMac(platform() === 'macos');
      } catch (e) {
        setIsMac(navigator.userAgent.includes('Mac'));
      }
    };

    checkPlatform();
  }, []);

  // Start the selected summary model only after the backend recommendation is known.
  useEffect(() => {
    if (summaryDownloadStartedRef.current) return;
    if (!selectedSummaryModel) return;
    summaryDownloadStartedRef.current = true;

    startSummaryDownload();
  }, [selectedSummaryModel]);

  // Listen to Summary Model download progress (always downloading for builtin-ai)
  useEffect(() => {
    const unlisten = listen<{
      model: string;
      progress: number;
      downloaded_mb?: number;
      total_mb?: number;
      speed_mbps?: number;
      status: string;
      error?: string;
    }>('builtin-ai-download-progress', (event) => {
      const { model, progress, downloaded_mb, total_mb, speed_mbps, status, error } = event.payload;
      if (selectedSummaryModel && model === selectedSummaryModel) {
        setSummaryState((prev) => ({
          ...prev,
          status: status === 'completed'
            ? 'completed'
            : status === 'error'
            ? 'error'
            : 'downloading',
          progress,
          downloadedMb: downloaded_mb ?? prev.downloadedMb,
          totalMb: (total_mb ?? prev.totalMb) || getSummaryModelSizeMb(model),
          speedMbps: speed_mbps ?? prev.speedMbps,
          error: status === 'error' ? toUserMessage(error, '纪要模型下载失败，请重试。') : undefined,
        }));

        if (status === 'completed' || progress >= 100) {
          setSummaryModelDownloaded(true);
        }
      }
    });

    return () => {
      unlisten.then((fn) => fn());
    };
  }, [selectedSummaryModel]);

  useEffect(() => {
    const modelForSize = selectedSummaryModel || recommendedSummaryModel;
    if (!modelForSize) return;

    setSummaryState((prev) => ({
      ...prev,
      status: summaryModelDownloaded
        ? 'completed'
        : prev.status === 'completed'
        ? 'waiting'
        : prev.status,
      progress: summaryModelDownloaded
        ? 100
        : prev.status === 'completed'
        ? 0
        : prev.progress,
      totalMb: prev.totalMb || getSummaryModelSizeMb(modelForSize),
    }));
  }, [selectedSummaryModel, recommendedSummaryModel, summaryModelDownloaded]);

  const startSummaryDownload = async () => {
    if (!summaryModelDownloaded && selectedSummaryModel) {
      try {
        setSummaryState((prev) => ({
          ...prev,
          status: 'downloading',
          totalMb: getSummaryModelSizeMb(selectedSummaryModel),
        }));
        await startBackgroundDownloads({
          includeParakeet: false,
          includeSummary: true,
          summaryModel: selectedSummaryModel,
        });
      } catch (error) {
        console.error('Failed to start summary model download:', error);
        setSummaryState((prev) => ({ ...prev, status: 'error', error: toUserMessage(error, '模型下载未能开始，请重试。') }));
      }
    }
  };

  const handleContinue = async () => {
    if (!speechReady) return;
    // Check if downloads are complete for toast notification
    const downloadsComplete = speechState.status === 'completed' &&
      summaryState.status === 'completed';

    // Show toast if downloads still in progress
    if (!downloadsComplete) {
      toast.info('模型将在后台继续下载', {
        description: '你可以先使用其他功能，转写模型准备好后即可录音。',
        duration: 5000,
      });
    }

    if (isMac) {
      // macOS: Go to Permissions step (will complete after permissions granted)
      goNext();
    } else {
      // Non-macOS: Complete onboarding immediately (downloads continue in background)
      setIsCompleting(true);
      try {
        await completeOnboarding();

        // Small delay to ensure state is saved before reload
        await new Promise(resolve => setTimeout(resolve, 100));

        window.location.reload();
      } catch (error) {
        console.error('Failed to complete onboarding:', error);
        toast.error('无法完成设置', {
          description: '请重试。',
        });
        setIsCompleting(false);
      }
    }
  };

  const renderDownloadCard = (
    title: string,
    icon: React.ReactNode,
    state: DownloadState,
    modelSize: string,
    sizeUnit = 'MB'
  ) => (
    <div className="bg-white rounded-xl border border-gray-200 p-5">
      <div className="flex items-center justify-between mb-4">
        <div className="flex items-center gap-3">
          <div className="w-10 h-10 rounded-full bg-gray-100 flex items-center justify-center">
            {icon}
          </div>
          <div>
            <h3 className="font-medium text-gray-900">{DOWNLOAD_CARD_LABELS[title] || toUserMessage(title, '本地模型')}</h3>
            <p className="text-sm text-gray-500">{modelSize}</p>
          </div>
        </div>
        <div>
          {state.status === 'waiting' && (
            <span className="text-sm text-gray-500">等待下载…</span>
          )}
          {state.status === 'downloading' && (
            <Loader2 className="w-5 h-5 text-gray-700 animate-spin" />
          )}
          {state.status === 'completed' && (
            <div className="w-6 h-6 rounded-full bg-green-100 flex items-center justify-center">
              <Check className="w-4 h-4 text-green-600" />
            </div>
          )}
          {state.status === 'error' && (
            <span className="text-sm text-red-500">下载失败</span>
          )}
          {state.status === 'cancelled' && (
            <span className="text-sm text-gray-500">已取消</span>
          )}
        </div>
      </div>

      {/* Progress Bar */}
      {(state.status === 'downloading' || state.status === 'completed') && (
        <div className="space-y-2">
          <div className="w-full h-2 bg-gray-200 rounded-full overflow-hidden">
            <div
              className="h-full bg-gradient-to-r from-gray-700 to-gray-900 rounded-full transition-all duration-300"
              style={{ width: `${state.progress}%` }}
            />
          </div>
          <div className="flex items-center justify-between text-sm">
            <span className="text-gray-600">
              {state.downloadedMb.toFixed(1)} {sizeUnit} / {state.totalMb.toFixed(1)} {sizeUnit}
            </span>
            <div className="flex items-center gap-2">
              {state.speedMbps > 0 && (
                <span className="text-gray-500">
                  {state.speedMbps.toFixed(1)} {sizeUnit}/s
                </span>
              )}
              <span className="font-semibold text-gray-900">
                {Math.round(state.progress)}%
              </span>
            </div>
          </div>
        </div>
      )}

      {(state.status === 'error' || state.status === 'cancelled') && (
        <div className="mt-2 p-3 bg-red-50 border border-red-200 rounded-md">
          <p className="text-sm text-red-600 font-medium">
            {state.status === 'cancelled' ? '下载已取消' : '下载失败'}
          </p>
          {state.error && <p className="text-xs text-red-500 mt-1">{toUserMessage(state.error, '模型下载失败，请重试。')}</p>}
          {(title === 'Transcription Engine' || title === 'Summary Engine') && (
            <button
              onClick={title === 'Transcription Engine' ? handleRetryDownload : handleRetrySummaryDownload}
              className="mt-3 w-full h-9 px-4 bg-gray-900 hover:bg-gray-800 text-white text-sm font-medium rounded-md transition-colors flex items-center justify-center gap-2"
            >
              <svg className="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2}
                      d="M4 4v5h.582m15.356 2A8.001 8.001 0 004.582 9m0 0H9m11 11v-5h-.581m0 0a8.003 8.003 0 01-15.357-2m15.357 2H15" />
              </svg>
              重新下载
            </button>
          )}
        </div>
      )}
    </div>
  );

  return (
    <OnboardingContainer
      title="正在准备模型"
      description="优先使用已有的本地转写模型。"
      step={3}
      totalSteps={isMac ? 4 : 3}
    >
      <div className="flex flex-col items-center space-y-6">
        {/* Download Cards */}
        <div className="w-full max-w-lg space-y-4">
          {renderDownloadCard(
            'Transcription Engine',
            <Mic className="w-5 h-5 text-gray-600" />,
            speechState,
            speechModel
          )}

          {renderDownloadCard(
            'Summary Engine',
            <Sparkles className="w-5 h-5 text-gray-600" />,
            summaryState,
            getSummaryModelSizeLabel(selectedSummaryModel || recommendedSummaryModel),
            'MiB'
          )}
        </div>

        {/* Info Message - Only show when speech recognition is ready */}
        <AnimatePresence>
          {speechReady && !summaryModelDownloaded && (
            <motion.div
              initial={{ opacity: 0, y: -10 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -10 }}
              transition={{ duration: 0.3, ease: 'easeOut' }}
              className="w-full max-w-lg bg-gray-100 rounded-lg p-4 text-sm text-gray-800"
            >
              <div className="flex items-start gap-3">
                <Download className="w-5 h-5 text-gray-600 flex-shrink-0 mt-0.5" />
                <div>
                  <p className="font-medium">你可以先继续设置</p>
                  <p className="text-gray-700 mt-1">
                    纪要模型将在后台继续下载。
                  </p>
                </div>
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {/* Continue Button */}
        <div className="w-full max-w-xs">
          <Button
            onClick={handleContinue}
            disabled={!speechReady || isCompleting}
            className="w-full h-11 bg-gray-900 hover:bg-gray-800 text-white disabled:opacity-50 disabled:cursor-not-allowed"
          >
            {(isCompleting || !speechReady) ? (
              <Loader2 className="w-4 h-4 mr-2 animate-spin" />
            ) : (
              '继续'
            )}
          </Button>
        </div>
      </div>
    </OnboardingContainer>
  );
}

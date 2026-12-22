"use client";
import { useState, useEffect, useRef } from 'react';
import { useRouter } from 'next/navigation';
import { MeetingSummary, SummaryProcessResponse } from '@/types';
import { useSidebar } from '@/components/Sidebar/SidebarProvider';
import Analytics from '@/lib/analytics';
import { invoke } from '@tauri-apps/api/core';
import { toast } from 'sonner';
import { TranscriptPanel } from '@/components/MeetingDetails/TranscriptPanel';
import { SummaryPanel } from '@/components/MeetingDetails/SummaryPanel';
import { AgentHandoffDrawer } from '@/components/MeetingDetails/AgentHandoffDrawer';
import { QuickHandoffStrip } from '@/components/QuickHandoffStrip';
import { MeetingDetailsSplitView, type MeetingDetailsTab } from '@/components/MeetingDetails/MeetingDetailsSplitView';
import { AutoHandoffPlan, loadAutoHandoffPlan } from '@/types/agent-handoff';
import { ModelConfig } from '@/components/ModelSettingsModal';

// Custom hooks
import { useMeetingData } from '@/hooks/meeting-details/useMeetingData';
import { useSummaryGeneration } from '@/hooks/meeting-details/useSummaryGeneration';
import { useTemplates } from '@/hooks/meeting-details/useTemplates';
import { useCopyOperations } from '@/hooks/meeting-details/useCopyOperations';
import { useMeetingOperations } from '@/hooks/meeting-details/useMeetingOperations';
import { useConfig } from '@/contexts/ConfigContext';
import { useSpeakerTranscript } from '@/hooks/meeting-details/useSpeakerTranscript';
import { CalendarDays, FileText } from 'lucide-react';

export default function PageContent({
  meeting,
  summaryData,
  initialSummary,
  source = null,
  shouldAutoGenerate = false,
  onAutoGenerateComplete,
  onMeetingUpdated,
  onRefetchTranscripts,
  // Pagination props for efficient transcript loading
  segments,
  hasMore,
  isLoadingMore,
  totalCount,
  loadedCount,
  onLoadMore,
}: {
  meeting: any;
  summaryData: MeetingSummary | null;
  initialSummary: SummaryProcessResponse | null;
  source?: string | null;
  shouldAutoGenerate?: boolean;
  onAutoGenerateComplete?: () => void;
  onMeetingUpdated?: () => Promise<void>;
  onRefetchTranscripts?: () => Promise<void>;
  // Pagination props
  segments?: any[];
  hasMore?: boolean;
  isLoadingMore?: boolean;
  totalCount?: number;
  loadedCount?: number;
  onLoadMore?: () => void;
}) {
  console.log('📄 PAGE CONTENT: Initializing with data:', {
    meetingId: meeting.id,
    summaryDataKeys: summaryData ? Object.keys(summaryData) : null,
    transcriptsCount: meeting.transcripts?.length
  });

  // State
  const router = useRouter();
  const [customPrompt, setCustomPrompt] = useState<string>('');
  const isRecording = false;
  const [activeTab, setActiveTab] = useState<MeetingDetailsTab>('transcript');
  const [agentDrawerOpen, setAgentDrawerOpen] = useState(false);
  const [autoLaunchPlan, setAutoLaunchPlan] = useState<AutoHandoffPlan | null>(null);
  const autoHandoffTriggeredRef = useRef<string | null>(null);

  useEffect(() => {
    setAgentDrawerOpen(false);
    setAutoLaunchPlan(null);
  }, [meeting.id]);

  // Ref to store the modal open function from SummaryGeneratorButtonGroup
  const openModelSettingsRef = useRef<(() => void) | null>(null);
  const autoSwitchedSummaryMeetingIdsRef = useRef(new Set<string>());
  const manuallySelectedTabMeetingIdsRef = useRef(new Set<string>());
  const autoGenerationStartedMeetingIdRef = useRef<string | null>(null);

  // Sidebar context
  const { serverAddress } = useSidebar();

  // Get model config from ConfigContext
  const { modelConfig, setModelConfig, isModelConfigLoading } = useConfig();

  // Custom hooks
  const meetingData = useMeetingData({ meeting, summaryData, onMeetingUpdated });
  const speakers = useSpeakerTranscript(meeting.id);
  const templates = useTemplates();

  // Callback to register the modal open function
  const handleRegisterModalOpen = (openFn: () => void) => {
    console.log('📝 Registering modal open function in PageContent');
    openModelSettingsRef.current = openFn;
  };

  // Callback to trigger modal open (called from error handler)
  const handleOpenModelSettings = () => {
    console.log('🔔 Opening model settings from PageContent');
    if (openModelSettingsRef.current) {
      openModelSettingsRef.current();
    } else {
      console.warn('⚠️ Modal open function not yet registered');
    }
  };

  // Save model config to backend database and sync via event
  const handleSaveModelConfig = async (config?: ModelConfig) => {
    if (!config) return;
    try {
      await invoke('api_save_model_config', {
        provider: config.provider,
        model: config.model,
        whisperModel: config.whisperModel,
        apiKey: config.apiKey ?? null,
        ollamaEndpoint: config.ollamaEndpoint ?? null,
      });

      // Emit event so ConfigContext and other listeners stay in sync
      const { emit } = await import('@tauri-apps/api/event');
      await emit('model-config-updated', config);

      toast.success('模型设置已保存');
    } catch (error) {
      console.error('Failed to save model config:', error);
      toast.error('模型设置保存失败，请重试');
    }
  };

  const summaryGeneration = useSummaryGeneration({
    initialSummary,
    meeting,
    transcripts: meetingData.transcripts,
    modelConfig: modelConfig,
    isModelConfigLoading,
    selectedTemplate: templates.selectedTemplate,
    onMeetingUpdated,
    updateMeetingTitle: meetingData.updateMeetingTitle,
    setAiSummary: meetingData.setAiSummary,
    onOpenModelSettings: handleOpenModelSettings,
  });

  const copyOperations = useCopyOperations({
    meeting,
    transcripts: meetingData.transcripts,
    meetingTitle: meetingData.meetingTitle,
    aiSummary: meetingData.aiSummary,
    blockNoteSummaryRef: meetingData.blockNoteSummaryRef,
    speakerTranscript: speakers.transcript,
  });

  const meetingOperations = useMeetingOperations({
    meeting,
  });

  // Track page view
  useEffect(() => {
    Analytics.trackPageView('meeting_details');
  }, []);

  useEffect(() => {
    if (
      (meetingData.aiSummary || summaryGeneration.summaryStatus === 'completed')
      && !autoSwitchedSummaryMeetingIdsRef.current.has(meeting.id)
      && !manuallySelectedTabMeetingIdsRef.current.has(meeting.id)
    ) {
      autoSwitchedSummaryMeetingIdsRef.current.add(meeting.id);
      setActiveTab('summary');
    }
  }, [meeting.id, meetingData.aiSummary, summaryGeneration.summaryStatus]);

  // Auto-generate only after the model configuration has settled.
  useEffect(() => {
    if (
      !shouldAutoGenerate
      || summaryGeneration.summaryStatus !== 'idle'
      || isModelConfigLoading
      || meetingData.transcripts.length === 0
      || autoGenerationStartedMeetingIdRef.current === meeting.id
    ) {
      return;
    }

    autoGenerationStartedMeetingIdRef.current = meeting.id;
    console.log(`🤖 Auto-generating summary with ${modelConfig.provider}/${modelConfig.model}...`);
    onAutoGenerateComplete?.();
    void summaryGeneration.handleGenerateSummary('');
  }, [
    shouldAutoGenerate,
    meeting.id,
    meetingData.transcripts.length,
    isModelConfigLoading,
    modelConfig.provider,
    modelConfig.model,
    summaryGeneration.handleGenerateSummary,
    summaryGeneration.summaryStatus,
    onAutoGenerateComplete,
  ]);

  // Auto-trigger armed post-recording / post-transcription handoff plan when arriving from recording or import
  useEffect(() => {
    if (
      (source !== 'recording' && source !== 'import')
      || meetingData.transcripts.length === 0
      || autoHandoffTriggeredRef.current === meeting.id
    ) {
      return;
    }
    const armed = loadAutoHandoffPlan();
    if (armed.enabledAgents.length > 0) {
      autoHandoffTriggeredRef.current = meeting.id;
      setAutoLaunchPlan(armed);
      setAgentDrawerOpen(true);
    } else if (armed.sendToFeishu) {
      autoHandoffTriggeredRef.current = meeting.id;
      toast.info('已按录音前勾选，自动上传转写到飞书…');
      void copyOperations.handleUploadTranscriptToFeishu();
    }
  }, [source, meeting.id, meetingData.transcripts.length, copyOperations]);

  const meetingDate = new Date(meeting.created_at);
  const formattedDate = Number.isNaN(meetingDate.getTime()) ? null : new Intl.DateTimeFormat('zh-CN', {
    year: 'numeric', month: 'long', day: 'numeric', hour: '2-digit', minute: '2-digit',
  }).format(meetingDate);

  return (
    <div
      className="agb-page flex h-dvh min-h-0 min-w-0 flex-col bg-background text-foreground"
    >
      <header className="agb-header flex shrink-0 flex-wrap items-center justify-between gap-3 px-5 py-3.5 md:px-6">
        <div className="min-w-0 flex-1">
          <h1 className="break-words text-lg font-semibold leading-snug tracking-tight text-foreground md:text-xl">
            {meetingData.meetingTitle}
          </h1>
          {formattedDate && <p className="mt-1 flex items-center gap-1.5 text-xs text-muted-foreground">
            <CalendarDays className="h-3.5 w-3.5" aria-hidden="true" />
            <time dateTime={meeting.created_at}>{formattedDate}</time>
          </p>}
        </div>
        <span className="agb-chip inline-flex items-center gap-1.5 rounded-full border border-border bg-card px-2.5 py-1 text-xs text-muted-foreground">
          <FileText className="h-3.5 w-3.5" aria-hidden="true" />
          {totalCount ?? meetingData.transcripts.length} 段转写
        </span>
      </header>
      <div className="max-h-[32dvh] shrink-0 overflow-y-auto px-3 pb-2 pt-2 md:px-5">
        <QuickHandoffStrip
          mode="action"
          compact
          onExecuteNow={(plan) => {
            setAutoLaunchPlan(plan);
            setAgentDrawerOpen(true);
          }}
        />
      </div>
      <div className="flex min-h-0 flex-1 min-w-0 overflow-hidden px-3 pb-3 md:px-5 md:pb-4">
        <MeetingDetailsSplitView
          activeTab={activeTab}
          onTabChange={(tab) => {
            manuallySelectedTabMeetingIdsRef.current.add(meeting.id);
            setActiveTab(tab);
          }}
          transcriptMeta={`${totalCount ?? meetingData.transcripts.length} 段`}
          summaryMeta={
            meetingData.isSummaryDirty
              ? '未保存'
              : summaryGeneration.summaryStatus === 'processing' || summaryGeneration.summaryStatus === 'summarizing' || summaryGeneration.summaryStatus === 'regenerating'
                ? '生成中'
                : meetingData.aiSummary
                  ? '已就绪'
                  : undefined
          }
          transcript={
            <TranscriptPanel
              transcripts={meetingData.transcripts}
              customPrompt={customPrompt}
              onPromptChange={setCustomPrompt}
              onCopyTranscript={copyOperations.handleCopyTranscript}
              onCopyTranscriptMarkdown={copyOperations.handleCopyTranscriptMarkdown}
              onExportTranscript={copyOperations.handleExportTranscript}
              onUploadTranscriptFeishu={copyOperations.handleUploadTranscriptToFeishu}
              isUploadingTranscriptFeishu={copyOperations.isUploadingTranscriptFeishu}
              onOpenFeishuSettings={() => router.push('/settings?tab=feishu')}
              onSendToAgent={() => setAgentDrawerOpen(true)}
              onOpenMeetingFolder={meetingOperations.handleOpenMeetingFolder}
              isRecording={isRecording}
              disableAutoScroll={true}
              usePagination={true}
              segments={segments}
              hasMore={hasMore}
              isLoadingMore={isLoadingMore}
              totalCount={totalCount}
              loadedCount={loadedCount}
              onLoadMore={onLoadMore}
              meetingId={meeting.id}
              meetingFolderPath={meeting.folder_path}
              onRefetchTranscripts={onRefetchTranscripts}
              speakers={speakers}
            />
          }
          summary={
            <SummaryPanel
              meeting={meeting}
              meetingTitle={meetingData.meetingTitle}
              summaryRef={meetingData.blockNoteSummaryRef}
              isSaving={meetingData.isSaving}
              isSummaryDirty={meetingData.isSummaryDirty}
              onSaveAll={meetingData.saveAllChanges}
              onCopySummary={copyOperations.handleCopySummary}
              onCopySummaryMarkdown={copyOperations.handleCopySummaryMarkdown}
              onExportSummary={copyOperations.handleExportSummary}
              onUploadSummaryFeishu={copyOperations.handleUploadSummaryToFeishu}
              isUploadingSummaryFeishu={copyOperations.isUploadingSummaryFeishu}
              onSendToAgent={() => setAgentDrawerOpen(true)}
              aiSummary={meetingData.aiSummary}
              summaryStatus={summaryGeneration.summaryStatus}
              transcripts={meetingData.transcripts}
              modelConfig={modelConfig}
              setModelConfig={setModelConfig}
              onSaveModelConfig={handleSaveModelConfig}
              onGenerateSummary={summaryGeneration.handleGenerateSummary}
              onStopGeneration={summaryGeneration.handleStopGeneration}
              customPrompt={customPrompt}
              onSaveSummary={meetingData.handleSaveSummary}
              onSummaryChange={meetingData.handleSummaryChange}
              onDirtyChange={meetingData.setIsSummaryDirty}
              summaryError={summaryGeneration.summaryError}
              onRegenerateSummary={summaryGeneration.handleRegenerateSummary}
              getSummaryStatusMessage={summaryGeneration.getSummaryStatusMessage}
              availableTemplates={templates.availableTemplates}
              selectedTemplate={templates.selectedTemplate}
              onTemplateSelect={templates.handleTemplateSelection}
              isModelConfigLoading={isModelConfigLoading}
              onOpenModelSettings={handleRegisterModalOpen}
              speakerSummaryStale={!!speakers.transcript
                && summaryGeneration.summarySpeakerRevision !== speakers.transcript.updated_at}
              isSpeakerTranscriptBusy={!!speakers.busy || speakers.isLoading}
            />
          }
        />
      </div>
      <AgentHandoffDrawer
        open={agentDrawerOpen}
        onOpenChange={setAgentDrawerOpen}
        meetingId={meeting.id}
        meetingTitle={meetingData.meetingTitle || meeting.title}
        autoLaunchPlan={autoLaunchPlan}
        onAutoLaunchConsumed={() => setAutoLaunchPlan(null)}
      />
    </div>
  );
}

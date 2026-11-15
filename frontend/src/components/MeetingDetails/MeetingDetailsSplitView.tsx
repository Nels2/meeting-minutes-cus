'use client';

import { useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { FileText, MessageSquare, RotateCcw, Sparkles } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';

const STORAGE_KEY = 'meetily.meetingDetails.paneRatios';
const MIN_TRANSCRIPT_WIDTH = 280;
const MIN_SUMMARY_WIDTH = 360;
const MIN_CHAT_WIDTH = 280;
const MIN_DESKTOP_WIDTH = MIN_TRANSCRIPT_WIDTH + MIN_SUMMARY_WIDTH + MIN_CHAT_WIDTH;
const DEFAULT_RATIOS = { transcript: 0.3, chat: 0.25 };

const TABS = [
  { value: 'transcript' as const, label: 'Transcript', icon: FileText },
  { value: 'summary' as const, label: 'Summary', icon: Sparkles },
  { value: 'chat' as const, label: 'Chat', icon: MessageSquare },
];

export type MeetingDetailsTab = (typeof TABS)[number]['value'];

interface PaneRatios { transcript: number; chat: number; }

interface MeetingDetailsSplitViewProps {
  transcript: ReactNode;
  summary: ReactNode;
  chat: ReactNode;
  activeTab: MeetingDetailsTab;
  onTabChange: (tab: MeetingDetailsTab) => void;
}

function readStoredRatios(): PaneRatios {
  if (typeof window === 'undefined') return DEFAULT_RATIOS;
  try {
    const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) || 'null') as PaneRatios | null;
    if (stored && Number.isFinite(stored.transcript) && Number.isFinite(stored.chat) && stored.transcript > 0 && stored.chat > 0 && stored.transcript + stored.chat < 1) return stored;
  } catch { /* Layout persistence is optional. */ }
  return DEFAULT_RATIOS;
}

function writeStoredRatios(ratios: PaneRatios): void {
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify(ratios)); } catch { /* Layout persistence is optional. */ }
}

export function MeetingDetailsSplitView({ transcript, summary, chat, activeTab, onTabChange }: MeetingDetailsSplitViewProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const dragging = useRef<'transcript' | 'chat' | null>(null);
  const [ratios, setRatios] = useState<PaneRatios>(DEFAULT_RATIOS);
  const [isDesktop, setIsDesktop] = useState(false);

  const constrainRatios = useCallback((next: PaneRatios, width: number): PaneRatios => {
    if (width <= 0) return next;
    const transcriptMin = MIN_TRANSCRIPT_WIDTH / width;
    const chatMin = MIN_CHAT_WIDTH / width;
    const summaryMin = MIN_SUMMARY_WIDTH / width;
    const transcript = Math.max(transcriptMin, Math.min(1 - chatMin - summaryMin, next.transcript));
    const chat = Math.max(chatMin, Math.min(1 - transcript - summaryMin, next.chat));
    return { transcript, chat };
  }, []);

  useEffect(() => { setRatios(readStoredRatios()); }, []);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const updateLayout = () => {
      const width = container.clientWidth;
      setIsDesktop(width >= MIN_DESKTOP_WIDTH);
      if (width >= MIN_DESKTOP_WIDTH) setRatios(current => constrainRatios(current, width));
    };
    updateLayout();
    const observer = new ResizeObserver(updateLayout);
    observer.observe(container);
    return () => observer.disconnect();
  }, [constrainRatios]);

  const updateForPointer = useCallback((kind: 'transcript' | 'chat', clientX: number) => {
    const container = containerRef.current;
    if (!container) return;
    const rect = container.getBoundingClientRect();
    if (rect.width < MIN_DESKTOP_WIDTH) return;
    setRatios(current => constrainRatios(
      kind === 'transcript'
        ? { ...current, transcript: (clientX - rect.left) / rect.width }
        : { ...current, chat: (rect.right - clientX) / rect.width },
      rect.width,
    ));
  }, [constrainRatios]);

  const finishResize = useCallback(() => {
    if (!dragging.current) return;
    dragging.current = null;
    setRatios(current => { writeStoredRatios(current); return current; });
  }, []);

  const onSeparatorKeyDown = useCallback((kind: 'transcript' | 'chat', event: React.KeyboardEvent<HTMLDivElement>) => {
    const width = containerRef.current?.clientWidth || 0;
    if (width < MIN_DESKTOP_WIDTH) return;
    const delta = 40 / width * (kind === 'transcript' ? 1 : -1);
    setRatios(current => {
      let next: PaneRatios | null = null;
      if (event.key === 'ArrowLeft') next = { ...current, [kind]: current[kind] - delta };
      if (event.key === 'ArrowRight') next = { ...current, [kind]: current[kind] + delta };
      if (event.key === 'Home') next = { ...current, [kind]: (kind === 'transcript' ? MIN_TRANSCRIPT_WIDTH : MIN_CHAT_WIDTH) / width };
      if (event.key === 'End') next = { ...current, [kind]: 1 - current[kind === 'transcript' ? 'chat' : 'transcript'] - MIN_SUMMARY_WIDTH / width };
      if (!next) return current;
      event.preventDefault();
      const constrained = constrainRatios(next, width);
      writeStoredRatios(constrained);
      return constrained;
    });
  }, [constrainRatios]);

  const resetLayout = useCallback(() => {
    const next = constrainRatios(DEFAULT_RATIOS, containerRef.current?.clientWidth || 0);
    setRatios(next);
    writeStoredRatios(next);
  }, [constrainRatios]);

  const separator = (kind: 'transcript' | 'chat', value: number, label: string) => {
    const width = containerRef.current?.clientWidth || MIN_DESKTOP_WIDTH;
    const other = kind === 'transcript' ? ratios.chat : ratios.transcript;
    const minimum = (kind === 'transcript' ? MIN_TRANSCRIPT_WIDTH : MIN_CHAT_WIDTH) / width;
    const maximum = 1 - other - MIN_SUMMARY_WIDTH / width;
    return <div role="separator" aria-orientation="vertical" aria-valuenow={Math.round(value * 100)} aria-valuemin={Math.round(minimum * 100)} aria-valuemax={Math.round(maximum * 100)} aria-valuetext={`${label} panel ${Math.round(value * 100)} percent`} aria-label={`Resize ${label} panel`} tabIndex={0} className={`group relative z-10 ${isDesktop ? 'flex' : 'hidden'} w-2 flex-shrink-0 cursor-col-resize items-stretch justify-center focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-blue-500`} onPointerDown={(event) => { event.preventDefault(); dragging.current = kind; event.currentTarget.setPointerCapture(event.pointerId); }} onPointerMove={(event) => { if (dragging.current === kind) updateForPointer(kind, event.clientX); }} onPointerUp={finishResize} onPointerCancel={finishResize} onKeyDown={(event) => onSeparatorKeyDown(kind, event)}><div className="h-full w-px bg-gray-200 transition-[width,background-color] duration-150 group-hover:w-1 group-hover:bg-blue-400 group-active:w-1 group-active:bg-blue-500 dark:bg-gray-800" /></div>;
  };

  const paneProps = (label: string) => isDesktop ? { role: 'region' as const, 'aria-label': label, tabIndex: -1 } : {};
  const style = { '--transcript-pane-width': `${ratios.transcript * 100}%`, '--chat-pane-width': `${ratios.chat * 100}%` } as CSSProperties;

  return (
    <Tabs value={activeTab} onValueChange={(value) => onTabChange(value as MeetingDetailsTab)} className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
      <div className={`${isDesktop ? 'hidden' : 'block'} shrink-0 border-b border-gray-200 bg-white px-2 dark:border-gray-800 dark:bg-gray-950`}><TabsList className="h-auto w-full justify-start gap-1 rounded-none bg-transparent p-0">{TABS.map(({ value, label, icon: Icon }) => <TabsTrigger key={value} value={value} className="flex items-center gap-2 rounded-none border-0 px-3 py-3 text-gray-600 data-[state=active]:bg-transparent data-[state=active]:text-blue-600 data-[state=active]:shadow-none"><Icon className="h-4 w-4" />{label}</TabsTrigger>)}</TabsList></div>
      <div ref={containerRef} className="relative flex min-h-0 min-w-0 flex-1 overflow-hidden" style={style}>
        <TabsContent value="transcript" forceMount className={`mt-0 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden ${isDesktop ? 'w-[var(--transcript-pane-width)] flex-none data-[state=inactive]:flex' : ''}`} {...paneProps('Transcript')}>{transcript}</TabsContent>
        {separator('transcript', ratios.transcript, 'Transcript')}
        <TabsContent value="summary" forceMount className={`mt-0 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden ${isDesktop ? 'data-[state=inactive]:flex' : ''}`} {...paneProps('Summary')}>{summary}</TabsContent>
        {separator('chat', ratios.chat, 'Chat')}
        <TabsContent value="chat" forceMount className={`mt-0 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden ${isDesktop ? 'w-[var(--chat-pane-width)] flex-none data-[state=inactive]:flex' : ''}`} {...paneProps('Chat')}>{chat}</TabsContent>
        {isDesktop && <Button variant="ghost" size="sm" onClick={resetLayout} className="absolute bottom-3 right-3 z-20 bg-white/90 text-xs shadow-sm dark:bg-gray-900/90" title="Reset meeting pane sizes"><RotateCcw className="h-3.5 w-3.5" />Reset layout</Button>}
      </div>
    </Tabs>
  );
}

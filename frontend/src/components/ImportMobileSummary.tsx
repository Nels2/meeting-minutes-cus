import { useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ask } from '@tauri-apps/plugin-dialog';
import { useRouter } from 'next/navigation';
import { toast } from 'sonner';
import { useSidebar } from '@/components/Sidebar/SidebarProvider';
import { Button } from '@/components/ui/button';

type ImportResult =
  | { status: 'imported' | 'alreadyImported'; meetingId: string }
  | { status: 'confirmReplace'; confirmation: string };

export function ImportMobileSummary() {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const { refetchMeetings } = useSidebar();
  const router = useRouter();

  const importFile = async (file: File) => {
    setBusy(true);
    try {
      if (file.size > 256 * 1024) throw new Error('Meetily summary files must be 256 KiB or smaller');
      const contents = await file.text();
      let result = await invoke<ImportResult>('import_mobile_summary', { contents });
      while (result.status === 'confirmReplace') {
        const replace = await ask('Replace the desktop summary and its local edits with this iPhone summary?', {
          title: 'Replace Meeting Summary',
          kind: 'warning',
        });
        if (!replace) return;
        result = await invoke<ImportResult>('import_mobile_summary', {
          contents,
          confirmation: result.confirmation,
        });
      }
      if (result.status === 'imported') {
        await refetchMeetings();
        toast.success('Meeting summary imported');
      } else {
        toast.info('This meeting summary is already up to date');
      }
      router.push(`/meeting-details?id=${result.meetingId}`);
    } catch (error) {
      toast.error(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <input
        ref={input}
        type="file"
        accept=".meetily"
        hidden
        onChange={(event) => {
          const file = event.currentTarget.files?.[0];
          event.currentTarget.value = '';
          if (file) void importFile(file);
        }}
      />
      <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => input.current?.click()}>
        {busy ? 'Importing…' : 'Import Meetily Summary'}
      </Button>
    </>
  );
}

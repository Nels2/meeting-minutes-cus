import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';

export function CustomWords() {
  const [value, setValue] = useState('');
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    invoke<string[]>('get_custom_words').then((words) => {
      setValue(words.join('\n'));
      setLoaded(true);
    }).catch(() => toast.error('Could not load custom words'));
  }, []);

  const save = async () => {
    setSaving(true);
    try {
      const words = await invoke<string[]>('save_custom_words', { words: value.split(/\r?\n/) });
      setValue(words.join('\n'));
      toast.success('Custom words saved');
    } catch (error) {
      toast.error(typeof error === 'string' ? error : 'Could not save custom words');
    } finally {
      setSaving(false);
    }
  };

  return (
    <section className="mt-6 space-y-3 rounded-lg border border-input bg-card p-6 text-card-foreground">
      <Label htmlFor="custom-words">Custom transcription words</Label>
      <p id="custom-words-help" className="text-sm text-muted-foreground">
        Enter one name, acronym, or phrase per line. Local Whisper uses these as spelling hints during recording, audio import, and retranscription.
      </p>
      <Textarea
        id="custom-words"
        aria-describedby="custom-words-help"
        value={value}
        disabled={!loaded || saving}
        onChange={(event) => setValue(event.target.value)}
      />
      <Button type="button" onClick={save} disabled={!loaded || saving}>Save Custom Words</Button>
    </section>
  );
}

import { useEffect, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { getSetting } from '../api/settings';

export const READING_SIZE_KEY = 'reading_size';
export function readingScale(value: string | null) {
  return value === '150' ? 1.5 : value === '125' ? 1.25 : 1;
}

export function useReadingSize() {
  const [scale, setScale] = useState(1);
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let generation = 0;
    let queue = Promise.resolve();
    const apply = (next: number) => {
      queue = queue.then(async () => {
        if (disposed) return;
        await getCurrentWebview().setZoom(next);
        if (!disposed) setScale(next);
      }).catch(console.error);
    };
    const read = async () => {
      const version = ++generation;
      const value = await getSetting(READING_SIZE_KEY);
      if (!disposed && generation === version) apply(readingScale(value));
    };
    const subscription = listen<{ key: string; value: string } | null>('settings-changed', ({ payload }) => {
      if (!payload) { void read().catch(console.error); return; }
      if (payload.key === READING_SIZE_KEY) { generation++; apply(readingScale(payload.value)); }
    });
    void subscription.then(() => { if (!disposed) return read(); }).catch(console.error);
    return () => { disposed = true; void subscription.then(stop => stop()).catch(console.error); };
  }, []);
  return scale;
}

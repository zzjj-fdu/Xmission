import { useCallback, useEffect, useRef, useState } from 'react';
import { currentMonitor, cursorPosition, getCurrentWindow } from '@tauri-apps/api/window';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { LogicalSize, PhysicalPosition, PhysicalSize } from '@tauri-apps/api/dpi';
import { edgePosition, nearEdge, type WidgetEdge } from './edgeGeometry';

type Fold = { side: WidgetEdge; width: number; height: number; y: number };
const visibleEdgeWidth = 12;

export function useEdgeHide(enabled: boolean) {
  const [fold, setFold] = useState<Fold | null>(null);
  const folded = useRef<Fold | null>(null);
  const busy = useRef(false);
  const watching = useRef(false);
  const enabledNow = useRef(enabled);
  enabledNow.current = enabled;
  const timer = useRef<ReturnType<typeof setTimeout>>();
  const operation = useRef<Promise<void>>(Promise.resolve());

  const reveal = useCallback(async () => {
    clearTimeout(timer.current);
    await operation.current;
    const saved = folded.current;
    if (!saved || busy.current) return;
    busy.current = true;
    try {
      const win = getCurrentWindow();
      const monitor = await currentMonitor();
      if (!monitor) return;
      const scale = monitor.scaleFactor;
      const area = monitor.workArea;
      const width = Math.min(saved.width, area.size.width / scale);
      const height = Math.min(saved.height, area.size.height / scale);
      const point = edgePosition(saved.side, area, { width: Math.round(width * scale), height: Math.round(height * scale) }, saved.y);
      await win.setPosition(new PhysicalPosition(point.x, point.y));
      await win.setMinSize(new LogicalSize(280, 160));
      await win.setSize(new LogicalSize(width, height));
      folded.current = null;
      setFold(null);
    } finally { busy.current = false; }
  }, []);

  const schedule = useCallback(() => {
    clearTimeout(timer.current);
    if (!watching.current || !enabledNow.current || busy.current || folded.current) return;
    async function check() {
      if (!watching.current || !enabledNow.current || busy.current || folded.current) return;
      const win = getCurrentWindow();
      if (!await win.isVisible()) return;
      const [p, size, monitor, cursor] = await Promise.all([
        win.outerPosition(), win.outerSize(), currentMonitor(), cursorPosition(),
      ]);
      if (!monitor || !watching.current || !enabledNow.current || busy.current || folded.current) return;
      // A native drag can put the cursor outside stale bounds during a DPI
      // transition. Do not resize the window until the OS releases the button.
      if (win.label === 'office-widget' && await invoke<boolean|null>('office_pointer_down')) { schedule(); return; }
      const { scaleFactor: scale, workArea: area } = monitor;
      const edge = nearEdge(p, size, area, scale);
      if (!edge) return;
      if (cursor.x >= p.x && cursor.x < p.x + size.width && cursor.y >= p.y && cursor.y < p.y + size.height) {
        // Native title-bar drags can swallow the WebView's mouseleave.
        schedule();
        return;
      }
      busy.current = true;
      const saved = { side: edge, width: size.width / scale, height: size.height / scale, y: p.y };
      folded.current = saved;
      setFold(saved);
      try {
        // Clip on this monitor so the rest of the panel cannot spill onto an adjacent display.
        const strip = new PhysicalSize(Math.round(visibleEdgeWidth * scale), Math.min(size.height, area.size.height));
        const point = edgePosition(edge, area, strip, p.y);
        await win.setMinSize(new LogicalSize(visibleEdgeWidth, 160));
        await win.setSize(strip);
        await win.setPosition(new PhysicalPosition(point.x, point.y));
      } catch (error) {
        // Never leave the UI in strip mode when a native resize/move failed.
        // Keep the saved geometry if recovery itself fails so reveal can retry.
        try {
          await win.setMinSize(new LogicalSize(280, 160));
          await win.setSize(new LogicalSize(saved.width, saved.height));
          await win.setPosition(new PhysicalPosition(p.x, p.y));
          folded.current = null;
          setFold(null);
        } catch (recoveryError) { console.error('[widget] 恢复窗口失败', recoveryError); }
        throw error;
      } finally {
        busy.current = false;
      }
    }
    timer.current = setTimeout(() => {
      operation.current = check().catch(error => console.error('[widget] 贴边收起失败', error));
    }, 350);
  }, []);

  useEffect(() => {
    if (!fold || !isTauri()) return;
    // Windows may swallow WebView enter events during native move/resize.
    // Poll only while folded, using actual physical bounds (including DPI and
    // any OS-imposed minimum width), rather than relying on a 12px DOM target.
    let active = true;
    let checking = false;
    const poll = async () => {
      if (checking || busy.current || !active || !folded.current) return;
      checking = true;
      try {
        const win = getCurrentWindow();
        if (!await win.isVisible()) return;
        const [point, size, cursor] = await Promise.all([win.outerPosition(), win.outerSize(), cursorPosition()]);
        if (active && cursor.x >= point.x && cursor.x < point.x + size.width && cursor.y >= point.y && cursor.y < point.y + size.height) await reveal();
      } catch (error) { console.error('[widget] 贴边恢复失败', error); }
      finally { checking = false; }
    };
    const interval = setInterval(() => { void poll(); }, 150);
    return () => { active = false; clearInterval(interval); };
  }, [fold, reveal]);

  useEffect(() => {
    if (!isTauri()) return;
    if (!enabled) { void reveal().catch(console.error); return; }
    watching.current = true;
    const moved = getCurrentWindow().onMoved(schedule).catch(error => { console.error(error); return () => {}; });
    schedule();
    return () => { watching.current = false; clearTimeout(timer.current); void moved.then(stop => stop()).catch(console.error); };
  }, [enabled, reveal, schedule]);

  return { fold, folded, reveal, schedule };
}

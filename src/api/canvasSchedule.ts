import { invoke } from '@tauri-apps/api/core';

export interface CanvasDatedItem {
  id: string;
  name: string;
  startTime: string;
  endTime: string;
  location: string | null;
  allDay: boolean;
  contextCode: string | null;
}

export function getCanvasSchedule(start: string, end: string) {
  return invoke<Record<string, CanvasDatedItem[]>>('canvas_sync_request', {
    request: { type: 'calendar', start, end },
  });
}

export interface CanvasScheduleReview {
  connected: boolean;
  enabled: boolean;
  hiddenCount: number;
  phase: 'disconnected' | 'pending' | 'cached' | 'partial' | 'current';
  lastSuccess: number | null;
}

type ReviewAction =
  | { type: 'scheduleReview' }
  | { type: 'setScheduleEnabled'; enabled: boolean }
  | { type: 'hideScheduleEvent'; id: string }
  | { type: 'restoreScheduleEvents' };

export function updateCanvasScheduleReview(request: ReviewAction = { type: 'scheduleReview' }) {
  return invoke<CanvasScheduleReview>('canvas_sync_request', { request });
}

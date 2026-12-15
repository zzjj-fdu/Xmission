import { invoke } from '@tauri-apps/api/core';
import type { Task } from './tasks';

/** 与 Rust 侧 RankedTask serde camelCase 一一对应（M2 契约 §2.5） */
export interface RankedTask {
  task: Task;
  score: number;
  reasons: string[];
  preparation?: PreparationNeed;
}

export interface PreparationNeed {
  eventId: string;
  eventTitle: string;
  eventAt: string;
  missingTask: boolean;
  currentGapMinutes: number;
  availableBeforeMinutes: number;
  estimatedMinutes: number | null;
}

/** Widget-only ordering; preparation context references real tasks and never creates calendar blocks. */
export async function getRankedToday(): Promise<RankedTask[]> {
  return invoke<RankedTask[]>('get_ranked_today');
}

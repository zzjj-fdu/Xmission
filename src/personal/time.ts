/** Personal scheduling rules. Explicit constraints always outrank inferred preferences. */
export type TimeKind = 'unscheduled' | 'deadline' | 'event';
export interface PersonalTime {
  kind: TimeKind;
  at: string | null;
  endAt?: string | null;
  estimatedMin: number | null;
}
export interface Interval { start: number; end: number }
export interface DayConstraints {
  window: Interval;
  occupied: Interval[];
  bufferMin: number;
  capacityMin: number;
  committedMin: number;
}
export type SlotProblem = 'invalid-time' | 'outside-window' | 'conflict' | 'buffer' | 'capacity' | 'after-deadline';

/** Date-only deadlines remain local dates; timed values may carry an explicit offset. */
export function localDateKey(value: string): string | null {
  if (/^\d{4}-\d{2}-\d{2}$/.test(value)) {
    const date = new Date(`${value}T12:00:00`);
    return Number.isFinite(date.getTime()) && dateKey(date) === value ? value : null;
  }
  const date = new Date(value);
  return Number.isFinite(date.getTime()) ? dateKey(date) : null;
}
export function dateKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
}
function validInterval(slot: Interval): boolean {
  return Number.isInteger(slot.start) && Number.isInteger(slot.end) && slot.start >= 0 && slot.end <= 1440 && slot.end > slot.start;
}

/** A deadline is a boundary, never a meeting occupying time after that boundary. */
export function eventInterval(time: PersonalTime, day: string): Interval | null {
  if (time.kind !== 'event' || !time.at || time.at.length === 10 || localDateKey(time.at) !== day) return null;
  const start = new Date(time.at);
  if (!Number.isFinite(start.getTime())) return null;
  const startMin = start.getHours() * 60 + start.getMinutes();
  let endMin: number;
  if (time.endAt) {
    const end = new Date(time.endAt);
    if (!Number.isFinite(end.getTime()) || end.getTime() <= start.getTime()) return null;
    endMin = localDateKey(time.endAt) === day ? end.getHours() * 60 + end.getMinutes() : 1440;
  } else {
    if (!time.estimatedMin || !Number.isFinite(time.estimatedMin) || time.estimatedMin <= 0) return null;
    endMin = Math.min(1440, startMin + time.estimatedMin);
  }
  const slot = { start: startMin, end: endMin };
  return validInterval(slot) ? slot : null;
}

export function assessSlot(slot: Interval, rules: DayConstraints, deadlineMin?: number): SlotProblem[] {
  if (!validInterval(slot) || !validInterval(rules.window) || rules.occupied.some(item => !validInterval(item)) ||
      !Number.isFinite(rules.bufferMin) || rules.bufferMin < 0 || !Number.isFinite(rules.capacityMin) || rules.capacityMin < 0 ||
      !Number.isFinite(rules.committedMin) || rules.committedMin < 0 ||
      (deadlineMin !== undefined && (!Number.isFinite(deadlineMin) || deadlineMin < 0 || deadlineMin > 1440))) return ['invalid-time'];
  const issues: SlotProblem[] = [];
  if (slot.start < rules.window.start || slot.end > rules.window.end) issues.push('outside-window');
  const overlaps = rules.occupied.some(item => slot.start < item.end && slot.end > item.start);
  if (overlaps) issues.push('conflict');
  else if (rules.occupied.some(item => slot.start < item.end + rules.bufferMin && slot.end + rules.bufferMin > item.start)) issues.push('buffer');
  if (rules.committedMin + slot.end - slot.start > rules.capacityMin) issues.push('capacity');
  if (deadlineMin !== undefined && slot.end > deadlineMin) issues.push('after-deadline');
  return issues;
}

export interface PlanningCandidate {
  status: string;
  doneToday?: boolean;
  time: PersonalTime;
  plannedDate?: string | null;
  recurrenceDue?: boolean;
}
/** Future deadlines are eligible for early work; future fixed appointments are not. */
export function canPlanToday(task: PlanningCandidate, today: string): boolean {
  return !['done', 'shelved'].includes(task.status) && !task.doneToday && task.time.kind !== 'event' &&
    (!task.plannedDate || task.plannedDate <= today) && task.recurrenceDue !== false;
}

/** Separate quiet upcoming disclosure from the user's explicit choices for today. */
export function personalTaskPlacement(task: PlanningCandidate, today: string, scheduledToday: boolean): 'today' | 'upcoming' | 'hidden' {
  if (task.status === 'shelved' || task.recurrenceDue === false) return 'hidden';
  if (scheduledToday || task.plannedDate && task.plannedDate <= today) return 'today';
  const due = task.time.at ? localDateKey(task.time.at) : null;
  if (task.plannedDate && task.plannedDate > today || due && due > today) return 'upcoming';
  return 'today';
}

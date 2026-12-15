import type { Task } from '../api/tasks';

/** Legacy tasks have no declared time kind. Only unmistakable appointments qualify. */
export function isFixedEvent(task: Pick<Task, 'timeKind' | 'title' | 'notes' | 'deadline' | 'recurrence'>): boolean {
  if (!task.deadline || task.recurrence !== 'none' || task.timeKind === 'deadline') return false;
  if (task.timeKind === 'event') return true;
  if (/准备|复习|预习|备考|完成|提交|作答|答题|撰写|购买|预订|订票|之前|以前|前完成|\b(?:review|revision|revise|practice|study|prepare|prep|finish|submit|complete)\b/i.test(task.title)) return false;
  return /出发|出差|乘坐|搭乘|航班|赴约|赴宴|看医生|就诊|体检|参加会议|开会|参加考试|参加面试|参加婚礼|测验|小测|期中|期末|\b(?:quiz|exam|midterm|final exam)\b/i.test(task.title);
}

/** Parse date-only values locally; JS otherwise treats them as UTC. */
export function taskDate(raw: string | null): Date | null {
  if (!raw) return null;
  const d = /^\d{4}-\d{2}-\d{2}$/.test(raw) ? new Date(`${raw}T12:00:00`) : new Date(raw);
  return Number.isFinite(d.getTime()) ? d : null;
}

export function localDay(date: Date): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${p(date.getMonth()+1)}-${p(date.getDate())}`;
}

export function localDateTimeInput(raw: string | null): string {
  if (!raw) return '';
  const date = /^\d{4}-\d{2}-\d{2}$/.test(raw) ? new Date(`${raw}T00:00:00`) : taskDate(raw);
  if (!date || !Number.isFinite(date.getTime())) return '';
  const p=(n:number)=>String(n).padStart(2,'0');
  return `${localDay(date)}T${p(date.getHours())}:${p(date.getMinutes())}`;
}

export function widgetEventVisible(task: Task, now = new Date()): boolean {
  if (!isFixedEvent(task)) return true;
  const at = taskDate(task.deadline);
  if (!at) return true;
  const tomorrow = new Date(now); tomorrow.setDate(tomorrow.getDate()+1);
  return localDay(at) <= localDay(tomorrow);
}

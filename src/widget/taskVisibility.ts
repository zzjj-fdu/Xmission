import type { Task } from '../api/tasks';
import type { CalendarCourseItem } from '../api/calendar';
import { isRecurring, isTaskDoneToday, recurringDueToday } from '../api/tasks';
import { isFixedEvent, localDay, taskDate, widgetEventVisible } from '../utils/taskTiming';

export function courseMinutes(courses: CalendarCourseItem[]): number {
  const minute = (v: string) => { const m=/^(\d{1,2}):(\d{2})$/.exec(v); return m && +m[1]<24 && +m[2]<60 ? +m[1]*60 + +m[2] : null; };
  const slots = courses.flatMap(c => { const a=minute(c.startTime), b=minute(c.endTime); return a!==null&&b!==null&&b>a ? [[a,b]] : []; }).sort((a,b)=>a[0]-b[0]);
  let total=0, end=-1;
  for (const [a,b] of slots) { total+=Math.max(0,b-Math.max(a,end)); end=Math.max(end,b); }
  return total;
}

/** Count only concrete obligations, not a backlog or optional recurring practice. */
export function busyToday(tasks: Task[], courses: CalendarCourseItem[], capacity = 240, now = new Date()): boolean {
  const day=localDay(now);
  const workDay=localDay(new Date(now.getTime()-4*3600_000));
  const candidates=tasks.filter(t => ['open','doing','overdue'].includes(t.status) && !isTaskDoneToday(t) && !isRecurring(t) && (
    t.status==='doing' || t.plannedDate===workDay || (taskDate(t.deadline) && localDay(taskDate(t.deadline)!)===day)
  ) && (!isFixedEvent(t) || !taskDate(t.deadline) || localDay(taskDate(t.deadline)!)===day));
  // An aggregate estimate on a parent must not count again alongside its children.
  const parentIds=new Set(candidates.map(t=>t.parentId).filter(Boolean));
  const work=candidates.filter(t=>!parentIds.has(t.id)).reduce((sum,t)=>sum+Math.max(0,t.estimatedMin??0),0);
  const classes=courseMinutes(courses);
  const budget=Number.isFinite(capacity) ? Math.max(60,Math.min(840,capacity)) : 240;
  return work>=budget || classes>=360 || work+classes>=budget+240;
}

export function widgetTasks(tasks: Task[], courses: CalendarCourseItem[], capacity = 240, now = new Date(), preparationIds: ReadonlySet<string> = new Set()): Task[] {
  const busy=busyToday(tasks,courses,capacity,now);
  const futureParents=new Set(tasks.filter(t=>!widgetEventVisible(t,now)).map(t=>t.id));
  return tasks.filter(t=>(!futureParents.has(t.parentId??'')||preparationIds.has(t.id)) && ['open','doing','overdue'].includes(t.status) && !isTaskDoneToday(t) &&
    (!isRecurring(t)||recurringDueToday(t,now)) && (widgetEventVisible(t,now)||preparationIds.has(t.id)) &&
    !(busy && isRecurring(t) && t.importance<=3 && t.status!=='doing' && !preparationIds.has(t.id)));
}

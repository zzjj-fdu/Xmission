import type {Task} from '../api/tasks';
import type {RankedTask,PreparationNeed} from '../api/scheduler';
import type { Scheduled } from '../api/planning';
import { isFixedEvent, taskDate } from '../utils/taskTiming';
export type WidgetRow = {kind:'task'; task:Task; children:Task[];position:number} | {kind:'preparation';task:Task;need:PreparationNeed;position:number};

export function todayRows(visible: Task[], ranked: RankedTask[] | null, all: Task[], now: Date,
  scheduled: ReadonlyMap<string, Scheduled>, manual: ReadonlySet<string>, extra: ReadonlySet<string> = new Set()): WidgetRow[] {
  const positions = new Map((ranked ?? []).map((r, index) => [r.task.id, index]));
  const rows = widgetRows(visible, ranked, all, now).flatMap<WidgetRow>(row =>
    row.kind === 'preparation' ? [row] : [row, ...row.children.map(task => ({...row, task, children: []}))]);
  const timestamp = now.getTime();
  const extraOrder = new Map([...extra].map((id,index)=>[id,index]));
  const priority = rows.map(row => {
    const task = row.task;
    const slot = scheduled.get(task.id);
    const start = slot ? Date.parse(slot.startsAt) : Infinity;
    const end = slot ? Date.parse(slot.endsAt) : Infinity;
    const due = task.deadline && task.deadline.length > 10 ? taskDate(task.deadline)?.getTime() ?? Infinity : Infinity;
    const fixed = isFixedEvent(task);
    const next = Math.min(start >= timestamp ? start : Infinity, due >= timestamp ? due : Infinity);
    let group = 5;
    if (task.status === 'doing') group = 0;
    else if (start <= timestamp && timestamp < end) group = 1;
    else if (next - timestamp <= 90 * 60000) group = 2;
    else if (manual.has(task.id)) group = 3;
    else if (row.kind === 'preparation' || ranked?.[positions.get(task.id) ?? -1]?.preparation) group = 4;
    else if (fixed || task.recurrence !== 'none') group = 6;
    const rank = extra.has(task.id) ? positions.size + extraOrder.get(task.id)! : positions.get(task.id) ?? Infinity;
    return {row, group, time: group === 2 ? next : 0, rank};
  });
  return priority.sort((a,b) => a.group-b.group || a.time-b.time || a.rank-b.rank ||
    b.row.task.importance-a.row.task.importance || a.row.task.id.localeCompare(b.row.task.id)).map(item => item.row);
}
/** Preserve the actual global rank while retaining parent/child disclosures. */
export function widgetRows(visible:Task[],ranked:RankedTask[]|null,allTasks:Task[],now=new Date()):WidgetRow[]{
 const source=new Map(allTasks.map(t=>[t.id,t]));
 const hints=(ranked??[]).flatMap((r,position)=>{
  const task=source.get(r.task.id),need=r.preparation;
  return task&&['open','doing','overdue'].includes(task.status)&&!task.doneToday&&need?.missingTask&&new Date(need.eventAt).getTime()>now.getTime()?[{kind:'preparation' as const,task,need,position}]:[];
 });
 const hintIds=new Set(hints.map(r=>r.task.id));
 const positions=new Map((ranked??[]).map((r,i)=>[r.task.id,i]));
 const tasks=visible.filter(t=>!hintIds.has(t.id)).sort((a,b)=>(positions.get(a.id)??Infinity)-(positions.get(b.id)??Infinity)||b.importance-a.importance||a.id.localeCompare(b.id));
 const byId=new Map(tasks.map(t=>[t.id,t]));
 const children=new Map<string,Task[]>();
 const roots:Task[]=[];
 for(const task of tasks){const parent=task.form==='side_quest'&&task.parentId?byId.get(task.parentId):undefined;if(parent?.form==='main_quest'){const list=children.get(parent.id)??[];list.push(task);children.set(parent.id,list)}else roots.push(task)}
 const rows:WidgetRow[]=roots.map((task,index)=>{const nested=children.get(task.id)??[];return{kind:'task',task,children:nested,position:Math.min(positions.get(task.id)??(ranked?.length??0)+index,...nested.map(c=>positions.get(c.id)??Infinity))}});
 return [...rows,...hints].sort((a,b)=>a.position-b.position||b.task.importance-a.task.importance||a.task.id.localeCompare(b.task.id));
}

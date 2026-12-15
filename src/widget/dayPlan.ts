import { isTaskDoneToday, type Task } from '../api/tasks'
import type {RankedTask} from '../api/scheduler'
import type {Scheduled} from '../api/planning'
import type {CalendarCourseItem} from '../api/calendar'
import {isFixedEvent,localDay,taskDate} from '../utils/taskTiming'

export type Advice = {id:string; minutes:number|null}
const minute = (date:Date) => date.getHours()*60 + date.getMinutes()
const clock = (value:string) => Number(value.slice(0,2))*60 + Number(value.slice(3,5))

// Extra recommendations are a view. They never overwrite a user's calendar or deadlines.
export function fillDay(tasks:Task[], ranks:RankedTask[], today:Set<string>, slots:Map<string,Scheduled>,
  courses:CalendarCourseItem[], capacity:number, now:Date, advice:Advice[], allSlots=[...slots.values()]) {
  const day=localDay(now)
  const busy=courses.filter(c=>!c.allDay).map(c=>[clock(c.startTime),clock(c.endTime)])
  const parents=new Set(tasks.filter(t=>t.status!=='done' && t.status!=='shelved').map(t=>t.parentId))
  const byId=new Map(tasks.map(t=>[t.id,t]))
  const suggested=new Map(advice.map((a,index)=>[a.id,{...a,index}]))
  const future=new Set<string>()
  const occupiedTasks = new Set(slots.keys())
  for(const s of allSlots) {
    const start=new Date(s.startsAt), end=new Date(s.endsAt)
    if(localDay(start)>day) future.add(s.taskId)
    if(localDay(start)>day || localDay(end)<day || !(end>start)) continue
    const begin=localDay(start)<day?0:minute(start)
    const finish=localDay(end)===day?minute(end):1440
    if (finish <= begin) continue
    occupiedTasks.add(s.taskId)
    busy.push([begin,finish])
    capacity-=finish-begin
  }
  for(const t of tasks) {
    if(!today.has(t.id) || slots.has(t.id)) continue
    const due=taskDate(t.deadline)
    if(isFixedEvent(t) && due && localDay(due)===day) {
      if(t.deadline!.length>10) busy.push([minute(due),minute(due)+(t.estimatedMin||60)])
    }
  }
  let cursor=Math.max(9*60,minute(now))
  const gaps:{start:number;end:number}[]=[]
  const stop=21*60
  for(const [start,end] of busy.sort((a,b)=>a[0]-b[0])) {
    if(!Number.isFinite(start+end)||end<=start) continue
    if(start-10>cursor && cursor<stop) gaps.push({start:cursor,end:Math.min(start-10,stop)})
    cursor=Math.max(cursor,end+10)
    if(cursor>=stop) break
  }
  if(cursor<stop) gaps.push({start:cursor,end:stop})
  const extra=new Map<string,{start:number;end:number}>()
  const candidates=ranks.flatMap(({task,reasons,preparation},rank)=>{
    const t=byId.get(task.id)
    if(!t || occupiedTasks.has(t.id) || parents.has(t.id) || future.has(t.id) || isFixedEvent(t) ||
       isTaskDoneToday(t) || t.status==='shelved' || (t.recurrence!=='none' && !today.has(t.id)) ||
       preparation?.missingTask || reasons.includes('今日暂缓')) return []
    const parent=t.parentId?byId.get(t.parentId):undefined
    if(parent && (parent.status==='done'||parent.status==='shelved'||future.has(parent.id))) return []
    if((t.plannedDate||parent?.plannedDate||'')>day) return []
    const due=taskDate(t.deadline||parent?.deadline||null)
    const hours=due?(due.getTime()-now.getTime())/3600000:Infinity
    const ai=suggested.get(t.id)
    const urgent=hours>=-24 && hours<=48
    let tier = 2
    if (today.has(t.id) && t.recurrence === 'none') tier = -1
    else if (urgent) tier = 0
    else if (ai) tier = 1
    else if (t.recurrence !== 'none') tier = 4
    else if (hours < -24) tier = 3
    return [{t,tier,rank:ai?.index??rank,minutes:t.estimatedMin||ai?.minutes||30}]
  })
  for(const {t,minutes} of candidates.sort((a,b)=>a.tier-b.tier||a.rank-b.rank)) {
    if(minutes>capacity || minutes<=0) continue
    const due=taskDate(t.deadline)
    const latest=due && localDay(due)===day && t.deadline!.length>10?minute(due):stop
    const gap=gaps.find(g=>Math.min(g.end,latest)-g.start>=minutes)
    if(!gap) continue
    extra.set(t.id,{start:gap.start,end:gap.start+minutes})
    gap.start+=minutes
    capacity-=minutes
  }
  return extra
}

export function groupTasks(tasks:Task[], all=tasks) {
  const byId=new Map(all.map(t=>[t.id,t]))
  const parents=new Set(all.map(t=>t.parentId).filter(Boolean))
  const groups=new Map<string,{key:string;title:string;tasks:Task[]}>()
  for(const t of tasks) {
    const parent=t.parentId?byId.get(t.parentId):parents.has(t.id)?t:undefined
    const category=/期末|期中|考试|小测|测验|复习|备考|\b(quiz|exam|midterm|finals?)\b/i.test(t.title)?'考试与复习':
      isFixedEvent(t)?'日程活动':t.recurrence!=='none'?'重复待办':
      /作业|论文|课程|实验|学习|报告/.test(t.title)||['study','read','write'].includes(t.icon)?'课程与学习':
      ['health','sport','chore','food','shopping','social','finance'].includes(t.icon)?'日常生活':
      t.form==='main_quest'?'长期目标':t.deadline?'有截止日期':'待安排'
    const key=parent?'parent:'+parent.id:category
    const group=groups.get(key)??{key,title:parent?.title??category,tasks:[]}
    if(parent===t) group.tasks.unshift(t)
    else group.tasks.push(t)
    groups.set(key,group)
  }
  return [...groups.values()]
}

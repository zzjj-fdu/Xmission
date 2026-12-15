import { useEffect, useMemo, useState } from 'react'
import { listen } from '@tauri-apps/api/event'
import { getDayDetail, type CalendarCourseItem } from '../api/calendar'
import { calendarTaskSlots, type Scheduled } from '../api/planning'
import { getSettings } from '../api/settings'
import { invoke } from '@tauri-apps/api/core'
import { fillDay, type Advice } from './dayPlan'
import { isTaskDoneToday, recurringDueToday, type Task } from '../api/tasks'
import type { RankedTask } from '../api/scheduler'
import { localDay, taskDate } from '../utils/taskTiming'
import { busyToday } from './taskVisibility'

export interface AgendaEntry {
  taskId: string
  title: string
  startMinute: number
  endMinute: number
  kind: 'scheduled' | 'suggested'
}

export function agendaEntries(tasks: Task[], slots: Scheduled[], suggestions: Map<string, {start:number; end:number}>, now: Date) {
  const active = new Map(tasks.filter(t => !isTaskDoneToday(t) && t.status !== 'shelved').map(t => [t.id,t]))
  const entries: AgendaEntry[] = []
  const day = localDay(now)
  const minute = (date:Date) => date.getHours()*60 + date.getMinutes()
  for (const slot of slots) {
    const task = active.get(slot.taskId)
    const start = new Date(slot.startsAt), end = new Date(slot.endsAt)
    if (!task || !(end > now && end > start) || localDay(start) > day || localDay(end) < day) continue
    entries.push({taskId:task.id, title:task.title, kind:'scheduled',
      startMinute:localDay(start) < day ? 0 : minute(start), endMinute:localDay(end) > day ? 1440 : minute(end)})
  }
  for (const [taskId, range] of suggestions) {
    const task = active.get(taskId)
    if (task) entries.push({taskId, title:task.title, kind:'suggested', startMinute:range.start, endMinute:range.end})
  }
  return entries.filter(row => row.endMinute > row.startMinute && row.endMinute > minute(now))
    .sort((a,b) => a.startMinute-b.startMinute || a.endMinute-b.endMinute || a.taskId.localeCompare(b.taskId))
}

export function todaySlots(slots: Scheduled[], now: Date) {
  const day = localDay(now)
  const result = new Map<string, Scheduled>()
  for (const slot of slots) {
    const start = new Date(slot.startsAt)
    const end = new Date(slot.endsAt)
    if (localDay(start) !== day || !(end > start)) continue
    const previous = result.get(slot.taskId)
    // Prefer the current block, then the nearest future block, then the last missed block.
    if (!previous || (new Date(previous.endsAt) <= now
      ? end > new Date(previous.endsAt)
      : end > now && start < new Date(previous.startsAt))) {
      result.set(slot.taskId, slot)
    }
  }
  return result
}

export function useTodayAgenda(tasks: Task[], ranked: RankedTask[] | null) {
  const [now, setNow] = useState(() => new Date())
  const [courses, setCourses] = useState<CalendarCourseItem[]>([])
  const [slots, setSlots] = useState<Scheduled[]>([])
  const [capacity, setCapacity] = useState(180)
  const [enabled, setEnabled] = useState(false)
  const [advice,setAdvice] = useState<Advice[]>([])
  const [ready,setReady] = useState(false)
  const day = localDay(now)
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 60000)
    return () => window.clearInterval(timer)
  }, [])
  useEffect(() => {
    let revision = 0
    const refresh = () => {
      const version = ++revision
      void Promise.all([getDayDetail(day),calendarTaskSlots(),getSettings()]).then(([d,s,settings])=>{
        if(revision!==version) return
        setCourses(d.courses)
        setSlots(s??[])
        setCapacity(Number(settings.daily_capacity_min)||180)
        setEnabled(settings.auto_schedule_enabled!=='false')
        setReady(true)
        if(settings.daily_ai_enabled==='false'||settings.auto_schedule_enabled==='false') {
          setAdvice([])
          return
        }
        void invoke<Advice[]>('daily_advice').then(rows=>{
          if(version===revision) setAdvice(Array.isArray(rows)?rows:[])
        }).catch(()=>{if(version===revision)setAdvice([])})
      }).catch(()=>{if(revision===version)setReady(false)})
    }
    let active = true
    const events = ['courses-changed','planning-changed','tasks-changed','settings-changed','llm-config-changed'].map(e => listen(e, () => { if (active) refresh() }))
    refresh()
    return () => { active = false; revision++; for (const event of events) void event.then(stop => stop()).catch(console.error) }
  }, [day])
  const agenda = useMemo(() => {
    const scheduled = todaySlots(slots, now)
    const workDay = localDay(new Date(now.getTime()-4*3600000))
    const busy = busyToday(tasks,courses,capacity,now)
    const prep = new Set((ranked ?? []).filter(r => r.preparation && !r.preparation.missingTask).map(r => r.task.id))
    const manual = new Set((ranked ?? []).filter(r => r.reasons.includes("尊重今日手动安排")).map(r => r.task.id))
    const today = new Set(tasks.filter(t => {
      if (isTaskDoneToday(t) || t.status === 'shelved') return false
      const deadline = taskDate(t.deadline)
      return manual.has(t.id) || scheduled.has(t.id) || t.status === 'doing' || t.plannedDate === workDay ||
        (!!deadline && localDay(deadline) === day) || prep.has(t.id) ||
        (recurringDueToday(t,now) && (!busy || t.importance > 3))
    }).map(t => t.id))
    const suggestions = enabled && ready ? fillDay(tasks,ranked??[],today,scheduled,courses,capacity,now,advice,slots) : new Map<string,{start:number;end:number}>()
    return {now, courses, capacity, entries: agendaEntries(tasks,slots,suggestions,now), ready, enabled, generatedAtMs: Date.now()}
  }, [tasks, ranked, slots, day, now, courses, capacity, enabled, ready, advice])
  useEffect(() => {
    if (!agenda.ready || ranked === null) return
    void invoke('publish_daily_agenda', {date:day, generatedAtMs:agenda.generatedAtMs, entries:agenda.entries}).catch(console.error)
  }, [agenda,day,ranked])
  return agenda
}

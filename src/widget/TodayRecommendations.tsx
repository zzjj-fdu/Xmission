import type { ReactNode } from 'react'
import type { Task } from '../api/tasks'
import { SectionHeader } from '../components/SectionHeader'
import { activeTheme } from '../themes'
import type { useTodayAgenda } from './useTodayAgenda'

const clock = (minutes: number) => [Math.floor(minutes / 60), minutes % 60]
  .map(value => String(value).padStart(2, '0')).join(':')

export function TodayRecommendations({agenda, tasks, renderRow, label = "今日推荐"}: {
  agenda: ReturnType<typeof useTodayAgenda>
  label?: string
  tasks: Task[]
  renderRow: (task: Task, time: string, rowKey: string) => ReactNode
}) {
  const byId = new Map(tasks.map(task => [task.id, task]))
  const {colors, font} = activeTheme
  return <section className="xm-today-recommendations" aria-label={label} style={{color:colors.text, fontFamily:font.body}}>
    <SectionHeader label={label} />
    {agenda.entries.map(({taskId, startMinute, endMinute, kind}) => {
      const task = byId.get(taskId)
      if (!task) return null
      const range = clock(startMinute) + '–' + clock(endMinute)
      const label = kind === 'scheduled' ? '已排时段' : '建议时段'
      const key = kind === 'suggested' ? 'suggested:'+taskId : 'slot:'+taskId+':'+startMinute
      return <div key={key} data-agenda-task={taskId} aria-label={task.title+'，'+label+' '+range}>
        {renderRow(task, range, key)}
      </div>
    })}
    {!agenda.entries.length && <p style={{color:colors.textMuted}}>{!agenda.ready ? '暂未取得今日安排' :
      !agenda.enabled ? '自动推荐已关闭' : '今天暂无推荐时段'}</p>}
  </section>
}

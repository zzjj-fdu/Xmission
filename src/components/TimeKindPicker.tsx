import { PixelSelect } from './PixelSelect';
import type { Task } from '../api/tasks';
import { activeTheme } from '../themes';

export function TimeKindPicker({value,onChange}:{value:NonNullable<Task['timeKind']>;onChange:(value:NonNullable<Task['timeKind']>)=>void}) {
  return <label style={{display:'flex',flexDirection:'column',gap:4,color:activeTheme.colors.textMuted,fontSize:12}}>
    时间性质
    <PixelSelect aria-label="任务时间性质" value={value} onChange={e=>onChange(e.target.value as NonNullable<Task['timeKind']>)}>
      <option value="auto">自动判断</option>
      <option value="event">到那天才能做（出行、赴约等）</option>
      <option value="deadline">此前完成（可提前准备）</option>
    </PixelSelect>
    {value==='event'&&<small>提前一天显示在悬浮窗，主页面始终保留。</small>}
  </label>;
}

import { useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { Task } from '../api/tasks';
import { isTaskDoneToday } from '../api/tasks';
import { TASK_CATEGORIES } from './PixelIcon';
import { PixelInput } from './PixelInput';
import { PixelSelect } from './PixelSelect';
import { JrpgButton } from './JrpgButton';
import { activeTheme } from '../themes';
import './completed-tasks.css';

const PAGE_SIZE = 20;
function completionTime(task: Task) {
  const raw = task.status === 'done' ? task.completedAt : task.lastDoneDate ? `${task.lastDoneDate}T04:00:00` : null;
  const time = raw ? new Date(raw).getTime() : 0;
  return Number.isFinite(time) ? time : 0;
}
export function CompletedTasks({ tasks, selectedTaskId, selectionVersion, renderTask, onCategorize, onDelete }: {
  tasks: Task[]; selectedTaskId?: string; selectionVersion?: number;
  renderTask: (task: Task) => ReactNode;
  onCategorize: (id: string, category: string) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [category, setCategory] = useState('all');
  const [sort, setSort] = useState('newest');
  const [limit, setLimit] = useState(PAGE_SIZE);
  const [selection, setSelection] = useState<Set<string>>(new Set());
  const [targetCategory, setTargetCategory] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const pending = useRef(false);
  const allCheckbox = useRef<HTMLInputElement>(null);
  const currentTasks = useRef(tasks); currentTasks.current = tasks;
  const completed = useMemo(() => tasks.filter(isTaskDoneToday), [tasks]);
  const results = useMemo(() => {
    const search = query.trim().toLocaleLowerCase();
    return completed.filter(t => (!search || t.title.toLocaleLowerCase().includes(search)) &&
      (category === 'all' || category === 'uncategorized' && !TASK_CATEGORIES.some(c => c.key === t.icon) || t.icon === category))
      .sort((a, b) => (sort === 'title' ? a.title.localeCompare(b.title, 'zh-CN') : sort === 'importance' ? b.importance - a.importance :
        (completionTime(a) - completionTime(b)) * (sort === 'oldest' ? 1 : -1)) || a.title.localeCompare(b.title, 'zh-CN') || a.id.localeCompare(b.id));
  }, [completed, query, category, sort]);
  const visibleSelected = results.filter(t => selection.has(t.id));
  const allSelected = results.length > 0 && visibleSelected.length === results.length;
  useEffect(() => { if (allCheckbox.current) allCheckbox.current.indeterminate = visibleSelected.length > 0 && !allSelected; }, [visibleSelected.length, allSelected]);
  useEffect(() => {
    const ids = new Set(completed.map(t => t.id));
    setSelection(previous => { const next = new Set([...previous].filter(id => ids.has(id))); return next.size === previous.size ? previous : next; });
  }, [completed]);
  useEffect(() => { setLimit(PAGE_SIZE); setSelection(new Set()); }, [query, category, sort]);
  const selectedIsCompleted = completed.some(t => t.id === selectedTaskId);
  useEffect(() => {
    if (selectedTaskId && selectedIsCompleted) {
      setOpen(true); setQuery(''); setCategory('all');
    }
    // A new external navigation request reveals the target even if the user had collapsed it.
  }, [selectedTaskId, selectionVersion, selectedIsCompleted]);
  const targetIndex = selectedTaskId ? results.findIndex(t => t.id === selectedTaskId) : -1;
  const shown = results.slice(0, Math.max(limit, targetIndex + 1));
  async function manage(action: 'category' | 'delete') {
    if (pending.current || !visibleSelected.length) return;
    const chosen = visibleSelected.map(t => ({ id: t.id, title: t.title }));
    if (action === 'delete' && !window.confirm(`删除所选的 ${chosen.length} 个已完成任务？`)) return;
    pending.current = true; setBusy(true); setNotice(''); setError('');
    let succeeded = 0; const failed: string[] = []; const succeededIds = new Set<string>();
    for (const task of chosen) {
      // A task reopened elsewhere while this operation runs is no longer a completed item.
      const latest = currentTasks.current.find(t => t.id === task.id);
      if (!latest || !isTaskDoneToday(latest)) { failed.push(task.title); continue; }
      try {
        if (action === 'delete') await onDelete(task.id); else await onCategorize(task.id, targetCategory);
        succeeded++; succeededIds.add(task.id);
      } catch { failed.push(task.title); }
    }
    setSelection(previous => new Set([...previous].filter(id => !succeededIds.has(id))));
    setNotice(`${action === 'delete' ? '已删除' : '已更改分类'} ${succeeded} 个任务。`);
    if (failed.length) setError(`${failed.length} 个任务未处理，请重试或检查它们是否已撤销完成：${failed.slice(0, 3).join('、')}${failed.length > 3 ? '…' : ''}`);
    pending.current = false; setBusy(false);
  }
  if (!completed.length) return notice || error ? <div className="xm-completed"><p role="status">{notice}</p>{error && <p role="alert">{error}</p>}</div> : null;
  const { colors, font } = activeTheme;
  return <section className="xm-completed" aria-label="已完成任务管理" style={{ color: colors.text, fontFamily: font.body, borderColor: colors.goldDark }}>
    <button type="button" className="xm-completed-disclosure" aria-expanded={open} aria-controls="xm-completed-content" onClick={() => setOpen(value => !value)} style={{ color: colors.textMuted }}>
      <span aria-hidden="true">{open ? '▾' : '▸'}</span><strong>已完成（{completed.length}）</strong><span>{open ? '收起' : '展开管理'}</span>
    </button>
    {open && <div id="xm-completed-content">
      <div className="xm-completed-filters">
        <PixelInput aria-label="搜索已完成任务" placeholder="搜索已完成任务" value={query} disabled={busy} onChange={e => setQuery(e.target.value)} />
        <PixelSelect aria-label="已完成任务排序" value={sort} disabled={busy} onChange={e => setSort(e.target.value)}>
          <option value="newest">最近完成</option><option value="oldest">最早完成</option><option value="title">按名称</option><option value="importance">按重要度</option>
        </PixelSelect>
        <PixelSelect aria-label="已完成任务分类" value={category} disabled={busy} onChange={e => setCategory(e.target.value)}>
          <option value="all">全部分类</option><option value="uncategorized">未分类</option>{TASK_CATEGORIES.map(c => <option key={c.key} value={c.key}>{c.label}</option>)}
        </PixelSelect>
      </div>
      <div className="xm-completed-management" style={{ borderColor: colors.goldDark }}>
        <label><input ref={allCheckbox} type="checkbox" aria-label="全选筛选结果" disabled={busy || !results.length} checked={allSelected} onChange={e => setSelection(e.target.checked ? new Set(results.map(t => t.id)) : new Set())} />全选筛选结果</label>
        <span aria-live="polite">已选 {visibleSelected.length} 项</span>
        <PixelSelect aria-label="所选任务分类" value={targetCategory} disabled={busy} onChange={e => setTargetCategory(e.target.value)}><option value="">未分类</option>{TASK_CATEGORIES.map(c => <option key={c.key} value={c.key}>{c.label}</option>)}</PixelSelect>
        <JrpgButton variant="ghost" disabled={busy || !visibleSelected.length} onClick={() => void manage('category')}>更改分类</JrpgButton>
        <JrpgButton variant="danger" disabled={busy || !visibleSelected.length} onClick={() => void manage('delete')}>{busy ? '处理中…' : '删除所选'}</JrpgButton>
      </div>
      {notice && <p role="status" className="xm-completed-notice">{notice}</p>}{error && <p role="alert" className="xm-completed-notice" style={{ color: colors.danger }}>{error}</p>}
      {!results.length && <p className="xm-completed-notice" style={{ color: colors.textMuted }}>没有符合条件的已完成任务</p>}
      {shown.map(task => <div className="xm-completed-row" key={task.id}>
        <input type="checkbox" aria-label={`选择已完成任务：${task.title}`} disabled={busy} checked={selection.has(task.id)} onChange={e => { const checked = e.target.checked; setSelection(previous => { const next = new Set(previous); if (checked) next.add(task.id); else next.delete(task.id); return next; }); }} />
        <div>{renderTask(task)}</div>
      </div>)}
      {shown.length < results.length && <JrpgButton variant="ghost" onClick={() => setLimit(shown.length + PAGE_SIZE)}>再显示 {Math.min(PAGE_SIZE, results.length - shown.length)} 项</JrpgButton>}
      <p className="xm-completed-count" style={{ color: colors.textMuted }}>显示 {shown.length} / {results.length} 项{category !== 'all' || query ? `，共 ${completed.length} 项已完成` : ''}</p>
    </div>}
  </section>;
}

import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';
import { createServer } from 'vite';
import React, { act } from 'react';
process.env.TZ = 'Asia/Shanghai';
const RealDate = Date;
let clock = new RealDate('2026-10-26T10:00:00+08:00').getTime();
globalThis.Date = class extends RealDate { constructor(...args) { super(...(args.length ? args : [clock])); } static now() { return clock; } };
const dom = new JSDOM('<div id="root"></div>', { url: 'http://localhost/' });
for (const key of ['window','document','HTMLElement','Element','Node','Event','MouseEvent']) globalThis[key] = dom.window[key];
globalThis.localStorage = dom.window.localStorage;
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
dom.window.HTMLElement.prototype.scrollIntoView = function() {};
const { createRoot } = await import('react-dom/client');
const base = { notes:null,form:'encounter',importance:3,urgency:3,deadline:null,estimatedMin:null,parentId:null,xpValue:10,createdAt:'2026-10-20',recurrence:'none',recurDays:null,lastDoneDate:null,doneToday:false,streak:0,plannedDate:null,status:'open',icon:'study',completedAt:null };
let tasks = [
  {...base,id:'trip',title:'周四出发去杭州',deadline:'2026-10-29T09:00'},
  {...base,id:'exam',title:'准备期中考试',form:'main_quest',deadline:'2026-10-29'},
  {...base,id:'chapter',title:'复习第三章',form:'side_quest',parentId:'exam'},
  {...base,id:'daily',title:'背英语',recurrence:'daily',estimatedMin:30},
  {...base,id:'report',title:'今天提交报告',deadline:'2026-10-26',estimatedMin:250},
];
const steps = [{id:'s1',taskId:'exam',parentStepId:null,title:'教材整理',orderIndex:0,status:'open',completedAt:null},
  {id:'s2',taskId:'exam',parentStepId:'s1',title:'整理第一章',orderIndex:1,status:'open',completedAt:null}];
window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {unregisterListener(){}};
window.__TAURI_INTERNALS__ = {metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},transformCallback:()=>0,async invoke(name,args={}) {
  if(name==='publish_daily_agenda') return;
  if(name==='daily_advice') return [];
  if(name==='calendar_task_slots') return [];
  if(name==='list_tasks') return structuredClone(tasks);
  if(name==='get_ranked_today') return tasks.map(task=>({task,score:1,reasons:[]}));
  if(name==='list_steps') return args.taskId==='exam'?steps:[];
  if(name==='get_llm_config') return {hasKey:false};
  if(name==='pomodoro_current') return null;
  if(name==='get_settings') return {};
  if(name==='get_day_detail') return {date:args.date,courses:[]};
  if(name.startsWith('plugin:')) return 0;
  throw Error(name);
}};
const server = await createServer({configFile:false,esbuild:{jsx:'automatic'},optimizeDeps:{noDiscovery:true,include:[],entries:[]},server:{middlewareMode:true,hmr:false,watch:null},appType:'custom'});
const root = createRoot(document.getElementById('root'));
const render = async (component, props={}) => act(async()=>{root.render(React.createElement(component,props));await new Promise(r=>setTimeout(r,30));});
try {
  const {widgetTasks,busyToday,courseMinutes}=await server.ssrLoadModule('/src/widget/taskVisibility.ts');
  const now=new Date();
  const {fillDay,groupTasks}=await server.ssrLoadModule('/src/widget/dayPlan.ts');
  const pool=Array.from({length:9},(_,i)=>({...base,id:String(i),title:'练习'+i,estimatedMin:20}));
  const queue=pool.map(task=>({task,reasons:[],score:1}));
  const fit=(capacity,courses=[],advice=[])=>fillDay(pool,queue,new Set(),new Map(),courses,capacity,now,advice);
  assert.ok(fit(180).size>3);
  assert.equal(fit(60).size,3);
  assert.equal(fit(180,[{startTime:'10:00',endTime:'23:00'}]).size,0);
  assert.deepEqual([...fit(20,[],[{id:'7',minutes:5}]).keys()],['7']);
  const family=[{...base,id:'final',title:'期末考试',form:'main_quest'},
    {...base,id:'math',title:'高数复习',form:'side_quest',parentId:'final'},
    {...base,id:'stats',title:'统计复习',form:'side_quest',parentId:'final'}];
  assert.deepEqual(groupTasks(family).map(g=>[g.title,g.tasks.length]),[['期末考试',3]]);
  const {todayRows}=await server.ssrLoadModule('/src/widget/taskOrdering.ts');
  const {todaySlots}=await server.ssrLoadModule('/src/widget/useTodayAgenda.ts');
  const slot=(taskId,start,end)=>({taskId,startsAt:'2026-10-26T'+start,endsAt:'2026-10-26T'+end});
  const slots=todaySlots([slot('current','09:00','10:30'),slot('current','17:00','18:00'),
    slot('next','11:00','11:30'),slot('next','08:00','09:00')],now);
  assert.equal(slots.get('current').startsAt.slice(11),'09:00');
  assert.equal(slots.get('next').startsAt.slice(11),'11:00');
  const agenda=['routine','parent','prep','manual','next','due','current','doing'].map(id=>({...base,id,title:id}));
  Object.assign(agenda[0],{recurrence:'daily'});
  Object.assign(agenda[1],{form:'main_quest'});
  Object.assign(agenda[5],{deadline:'2026-10-26T10:15',form:'side_quest',parentId:'parent'});
  agenda[7].status='doing';
  const ranks=agenda.map(task=>({task,reasons:[],preparation:task.id==='prep'?{missingTask:false}:null}));
  assert.deepEqual(todayRows(agenda,ranks,agenda,now,slots,new Set(['manual'])).map(r=>r.task.id),
    ['doing','current','due','next','manual','prep','parent','routine']);
  const trip=tasks[0], daily=tasks[3];
  assert.ok(!widgetTasks([trip],[],240,now).length);
  assert.equal(widgetTasks([trip],[],240,new Date('2026-10-28T00:01:00+08:00')).length,1,'event appears on the previous local day, including midnight');
  assert.equal(widgetTasks([{...trip,timeKind:'deadline'}],[],240,now).length,1,'explicit preparatory deadline overrides legacy wording');
  assert.equal(widgetTasks([{...trip,title:'准备出发的行李'}],[],240,now).length,1,'preparing for an event remains actionable');
  assert.equal(widgetTasks([{...trip,timeKind:'event',deadline:null}],[],240,now).length,1,'missing date never silently hides a task');
  assert.equal(widgetTasks([{...trip,form:'main_quest'},{...base,id:'ticket',title:'随行安排',parentId:trip.id,form:'side_quest'}],[],240,now).length,0,'children of hidden future events do not leak as orphans');
  assert.equal(widgetTasks([daily],[],240,now).length,1,'ordinary days retain routines');
  assert.equal(widgetTasks([{...daily,recurrence:'weekly',recurDays:'3'}],[],240,now).length,0,'weekly routine follows its due day');
  assert.equal(widgetTasks([{...daily,recurrence:'weekly',recurDays:'3'}],[],240,new Date('2026-10-28T10:00:00+08:00')).length,1,'injected day is also used by recurrence filtering');
  assert.equal(widgetTasks([{...daily,recurrence:'weekly',recurDays:'1'}],[],240,new Date('2026-10-27T03:00:00+08:00')).length,1,'before 4am keeps the previous task day');
  assert.equal(busyToday([{...tasks[4],deadline:'2026-11-01'}],[],240,now),false,'future estimated workload is not today’s load');
  assert.equal(busyToday([{...tasks[4],deadline:'2020-01-01'}],[],240,now),false,'a stale overdue backlog must not suppress habits indefinitely');
  assert.equal(busyToday([{...tasks[4],estimatedMin:null}],[],240,now),false,'unknown duration is not invented');
  assert.equal(busyToday([{...tasks[4],estimatedMin:120,form:'main_quest'},{...tasks[4],id:'sub',parentId:'report',estimatedMin:120}],[],240,now),false,'parent and child estimates are not counted twice');
  const courses=[{startTime:'08:00',endTime:'12:00'},{startTime:'10:00',endTime:'12:00'}];
  assert.equal(courseMinutes(courses),240,'overlapping classes are merged');
  assert.equal(widgetTasks([daily],courses,240,now).length,1,'four hours of class alone is not enough to suppress routines');
  assert.equal(widgetTasks([daily],[{startTime:'08:00',endTime:'14:00'}],240,now).length,0,'six hours of class is clearly busy');
  assert.equal(widgetTasks([{...daily,status:'doing'},tasks[4]],[],240,now).length,2,'an in-progress routine remains visible');
  assert.equal(widgetTasks([{...daily,plannedDate:'2026-10-26'},tasks[4]],[],240,now).length,1,'an existing daily plan does not defeat automatic busy-day filtering');
  const {QuestLog} = await server.ssrLoadModule('/src/widget/QuestLog.tsx');
  await render(QuestLog);
  assert.ok(!document.body.textContent.includes('周四出发去杭州'),'Monday must not show a Thursday-only trip');
  assert.ok(document.body.textContent.includes('准备期中考试'),'original project tree stays accessible below the recommendations');
  assert.ok(document.body.textContent.includes('今天提交报告'));
  assert.ok(!document.body.textContent.includes('背英语'),'busy days suppress optional practice');
  const {useTasksStore}=await server.ssrLoadModule('/src/store/tasks.ts');
  await act(async()=>useTasksStore.setState({tasks:tasks.map(t=>t.id==='report'?{...t,status:'done'}:t)}));
  assert.ok(document.body.textContent.includes('背英语'),'routines return when the heavy task is completed');
  const {default:TasksPage} = await server.ssrLoadModule('/src/pages/TasksPage.tsx');
  await render(TasksPage);
  const recommendations=document.querySelector('.task-list-panel section[aria-label="今日推荐"]');
  assert.ok(recommendations);
  assert.ok(document.getElementById('task-trip'),'original pending list retains future tasks');
  const disclosure=document.querySelector('[aria-label="收起准备期中考试的子任务"]');
  assert.ok(disclosure,'original parent disclosure is available');
  await act(async()=>disclosure.click());
  assert.ok(!document.getElementById('task-chapter'));
  await render(TasksPage,{selectedTaskId:'chapter',selectionVersion:1});
  assert.ok(document.getElementById('task-chapter'),'external navigation opens the child group');
  const {StepsPanel}=await server.ssrLoadModule('/src/components/StepsPanel.tsx');
  await render(StepsPanel,{taskId:'exam'});
  await act(async()=>document.querySelector('[aria-label="收起教材整理的子步骤"]').click());
  assert.ok(!document.body.textContent.includes('整理第一章'),'nested steps collapse independently');
  console.log('Widget date relevance, conservative routine filtering and both task/step disclosures passed.');
} finally { await act(async()=>root.unmount());await server.close();dom.window.close();globalThis.Date=RealDate; }

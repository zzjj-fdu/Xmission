import assert from 'node:assert/strict';
import {JSDOM} from 'jsdom';
import {createServer} from 'vite';
import React,{act} from 'react';
const dom=new JSDOM('<div id="root"></div>',{url:'http://localhost/'});
for(const key of ['window','document','HTMLElement','Element','Node','Event','MouseEvent'])globalThis[key]=dom.window[key];
globalThis.localStorage=dom.window.localStorage;
globalThis.IS_REACT_ACT_ENVIRONMENT=true;
dom.window.HTMLElement.prototype.scrollIntoView=function(){};
const {createRoot}=await import('react-dom/client');
const base={notes:null,form:'encounter',importance:3,urgency:3,deadline:null,estimatedMin:null,parentId:null,xpValue:10,createdAt:'2026-01-01',recurrence:'none',recurDays:null,lastDoneDate:null,doneToday:false,streak:0,plannedDate:null};
let tasks=[{...base,id:'active',title:'进行中的任务',status:'open',icon:'study',completedAt:null},
  {...base,id:'old',title:'测试批量旧任务',status:'done',icon:'study',completedAt:'2020-01-01'},
  {...base,id:'new',title:'测试批量新任务',status:'done',icon:'study',completedAt:'2030-01-01'},
  {...base,id:'daily',title:'今天的循环打卡',status:'open',recurrence:'daily',doneToday:true,lastDoneDate:'2026-10-25',icon:'sport',completedAt:null},
  ...Array.from({length:27},(_,i)=>({...base,id:'extra-'+i,title:'历史记录 '+i,status:'done',icon:'read',completedAt:'2026-01-02'}))];
let failDelete=false;const changes=[],deletes=[];
window.confirm=()=>true;
window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}};
window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},transformCallback:()=>0,async invoke(name,args={}){
  if(name==='list_tasks')return structuredClone(tasks);
  if(name==='get_ranked_today'||name==='list_steps')return [];
  if(name==='get_llm_config')return {hasKey:false};
  if(name==='get_settings')return {};
  if(name==='update_task'){changes.push(args);tasks=tasks.map(t=>t.id===args.id?{...t,...args.patch}:t);return tasks.find(t=>t.id===args.id);}
  if(name==='delete_task'){if(failDelete&&args.id==='old')throw Error('模拟删除失败');deletes.push(args.id);tasks=tasks.filter(t=>t.id!==args.id);return;}
  if(name.startsWith('plugin:'))return 0;
  throw Error(name);
}};
const server=await createServer({configFile:false,esbuild:{jsx:'automatic'},optimizeDeps:{noDiscovery:true,include:[],entries:[]},server:{middlewareMode:true,hmr:false,watch:null},appType:'custom'});
const root=createRoot(document.getElementById('root'));
const button=label=>[...document.querySelectorAll('button')].find(b=>b.textContent.includes(label));
const change=async(label,value)=>{const el=document.querySelector(`[aria-label="${label}"]`);assert.ok(el,label);await act(async()=>{const proto=el.tagName==='SELECT'?dom.window.HTMLSelectElement.prototype:dom.window.HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(proto,'value').set.call(el,value);el.dispatchEvent(new dom.window.Event(el.tagName==='SELECT'?'change':'input',{bubbles:true}));});};
try{
  const {default:TasksPage}=await server.ssrLoadModule('/src/pages/TasksPage.tsx');
  await act(async()=>{root.render(React.createElement(TasksPage));await new Promise(r=>setTimeout(r,20));});
  const disclosure=button('已完成');
  assert.ok(disclosure,'completed tasks must be a collapsible summary rather than a full list');
  assert.equal(disclosure.getAttribute('aria-expanded'),'false');
  assert.equal(document.getElementById('task-new'),null,'completed rows start collapsed');
  assert.ok(document.getElementById('task-active'));
  await act(async()=>disclosure.click());
  assert.equal(document.querySelectorAll('.xm-completed-row').length,20,'large histories render incrementally');
  assert.equal(document.querySelector('.xm-completed-row [id^="task-"]').id,'task-new','newest completions first');
  await change('已完成任务排序','oldest');
  assert.equal(document.querySelector('.xm-completed-row [id^="task-"]').id,'task-old');
  await change('搜索已完成任务','测试批量');
  assert.equal(document.querySelectorAll('.xm-completed-row').length,2);
  await act(async()=>document.querySelector('[aria-label="全选筛选结果"]').click());
  await change('所选任务分类','code');
  await act(async()=>button('更改分类').click());
  assert.equal(changes.length,2);assert.ok(changes.every(c=>c.patch.icon==='code'));
  await change('已完成任务分类','sport');
  assert.ok(document.body.textContent.includes('没有符合条件的已完成任务'));
  await change('搜索已完成任务','');
  assert.ok(document.getElementById('task-daily'),'recurring check-ins appear with completed tasks without changing their status');
  await change('已完成任务分类','code');
  await act(async()=>document.querySelector('[aria-label="全选筛选结果"]').click());
  failDelete=true;
  await act(async()=>button('删除所选').click());
  assert.equal(deletes.length,1,'partial failures are not reported as complete success');
  assert.ok(document.querySelector('.xm-completed [role="alert"]'));
  assert.ok(tasks.some(t=>t.id==='active'));
  assert.ok(tasks.some(t=>t.id==='old'));
  await act(async()=>root.render(React.createElement(TasksPage,{selectedTaskId:'extra-26',selectionVersion:1})));
  assert.ok(document.getElementById('task-extra-26'),'external task navigation clears filters and reveals paginated completed tasks');
  assert.equal(button('已完成').getAttribute('aria-expanded'),'true');
  console.log('Completed task collapse, pagination, sorting, classification, batch failure and external navigation passed.');
}finally{await act(async()=>root.unmount());await server.close();dom.window.close();}

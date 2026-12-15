import assert from 'node:assert/strict';
import {JSDOM} from 'jsdom';
import {createServer} from 'vite';
import React,{act} from 'react';
const dom=new JSDOM('<div id="root"></div>',{url:'http://localhost/'});
for(const key of ['window','document','HTMLElement','Event'])globalThis[key]=dom.window[key];
globalThis.IS_REACT_ACT_ENVIRONMENT=true;
const {createRoot}=await import('react-dom/client');
let status={phase:'idle',message:'尚未连接',mcpConnected:false,qqConnected:false,qqBound:false};
let releasePoll,releaseCancel,failCancel=false;
const actions=[];
const pollTimers=[];window.setInterval=fn=>{pollTimers.push(fn);return pollTimers.length;};window.clearInterval=()=>{};
window.__TAURI_INTERNALS__={async invoke(name,{action}={}){
  if(name==='claw_status')return releasePoll?await new Promise(r=>releasePoll.resolve=r):{...status};
  if(name==='claw_action'){
    actions.push(action);
    if(action==='cancel'){
      if(failCancel)throw Error('暂时无法取消');
      await new Promise(r=>releaseCancel=r);
      status={...status,phase:'cancelled',message:'配置已取消',progress:null};return {...status};
    }
    if(action==='cancelQr')return {...status};
    if(action==='qr'){status={...status,qrDataUrl:'data:image/png;base64,fixture'};return {...status};}
    status={...status,phase:'preparing',message:'正在下载组件',progress:40};return {...status};
  }
  throw Error(name);
}};
const server=await createServer({configFile:false,esbuild:{jsx:'automatic'},optimizeDeps:{noDiscovery:true,include:[],entries:[]},server:{middlewareMode:true,hmr:false,watch:null},appType:'custom'});
const root=createRoot(document.getElementById('root'));let continued=0;
const button=label=>[...document.querySelectorAll('button')].find(b=>b.textContent.includes(label));
try{
  const {ClawSetup}=await server.ssrLoadModule('/src/onboarding/ClawSetup.tsx');
  await act(async()=>root.render(React.createElement(ClawSetup,{qq:false,onContinue:()=>continued++})));
  await act(async()=>button('一键准备').click());
  assert.equal(document.querySelector('[role=progressbar]')?.getAttribute('aria-valuenow'),'40','render actual backend stage progress');
  assert.ok(button('取消配置'));assert.equal(button('取消配置').disabled,false);
  releasePoll={};await act(async()=>pollTimers.at(-1)());
  const stale={...status};
  await act(async()=>button('取消配置').click());
  assert.equal(button('稍后连接').disabled,true,'cannot leave while cancellation is pending');
  await act(async()=>releaseCancel());
  await act(async()=>releasePoll.resolve(stale));releasePoll=undefined;
  assert.ok(document.body.textContent.includes('配置已取消'),'late status poll cannot undo cancellation');
  assert.equal(document.querySelector('[role=progressbar]'),null);
  assert.equal(button('一键准备').disabled,false,'can retry after cancellation');
  await act(async()=>button('一键准备').click());
  failCancel=true;await act(async()=>button('取消配置').click());
  assert.ok(document.querySelector('[role=alert]'));assert.equal(button('取消配置').disabled,false,'failed cancellation can be retried');
  failCancel=false;
  const cancelledBefore=actions.filter(a=>a==='cancel').length;
  await act(async()=>button('稍后连接').click());
  assert.equal(continued,1,'leaving keeps the background download and continues immediately');
  assert.equal(actions.filter(a=>a==='cancel').length,cancelledBefore,'later connection must not cancel installation');
  await act(async()=>root.render(React.createElement(ClawSetup,{qq:true,onContinue:()=>continued++})));
  assert.ok(document.querySelector('[role=progressbar]'),'QQ page also shows ongoing background progress');
  status={...status,phase:'ready',mcpConnected:true,progress:100,error:null};
  await act(async()=>pollTimers.at(-1)());
  await act(async()=>button('显示 QQ 二维码').click());
  assert.ok(document.querySelector('.inn-qr img'));
  status={...status,qrDataUrl:null,qqBound:true,qqConnected:false,mcpConnected:false};
  await act(async()=>pollTimers.at(-1)());
  assert.equal(button('重新连接 QQ')?.disabled,false,'a bound but offline bot must have a recovery action');
  await act(async()=>button('重新连接 QQ').click());
  assert.equal(actions.at(-1),'start','reconnect uses saved binding rather than requesting another scan');
  status={phase:'stopped',message:'已停止',mcpConnected:false,qqConnected:false,qqBound:false};
  await act(async()=>pollTimers.at(-1)());
  assert.equal(button('准备并连接 QQ')?.disabled,false,'returning without a running host can resume on the QQ page');
  await act(async()=>button('准备并连接 QQ').click());
  status={...status,phase:'ready',mcpConnected:true};
  const scans=actions.filter(a=>a==='qr').length;
  await act(async()=>pollTimers.at(-1)());
  assert.equal(actions.filter(a=>a==='qr').length,scans+1,'an explicit request resumes preparation and then opens QR exactly once');
  await act(async()=>pollTimers.at(-1)());
  assert.equal(actions.filter(a=>a==='qr').length,scans+1);
  for (const online of [false, true]) {
    status={phase:'stopped',message:'已停止',mcpConnected:false,qqConnected:false,qqBound:false};
    await act(async()=>pollTimers.at(-1)());
    await act(async()=>button('准备并连接 QQ').click());
    status={phase:'ready',message:'已恢复保存的绑定',mcpConnected:true,qqConnected:online,qqBound:true};
    await act(async()=>pollTimers.at(-1)());
    assert.equal(actions.filter(a=>a==='qr').length,scans+1,'resuming with a saved binding must not start a fresh authorization');
  }
  console.log('OpenClaw background continuation, explicit cancel, QQ resume/reconnect and stale polls passed.');
}finally{await act(async()=>root.unmount());await server.close();dom.window.close();}

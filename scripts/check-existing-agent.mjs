import assert from 'node:assert/strict';
import {JSDOM} from 'jsdom';
import {createServer} from 'vite';
import React,{act} from 'react';
const dom=new JSDOM('<div id="root"></div>',{url:'http://localhost/'});
for(const key of ['window','document','HTMLElement','Event'])globalThis[key]=dom.window[key];
globalThis.IS_REACT_ACT_ENVIRONMENT=true;
globalThis.isTauri=true;
const {createRoot}=await import('react-dom/client');
const requests=[],settings={};let continued;
const callbacks=new Map(),listeners=new Map();let callbackId=0;
const status={enabled:false,running:false,endpoint:'http://127.0.0.1:43860/mcp',error:null,toolCount:20};
const config=JSON.stringify({mcp:{servers:{xmission:{url:status.endpoint,headers:{Authorization:'Bearer fixture-only'}}}}});
window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}};
window.__TAURI_INTERNALS__={transformCallback(callback){callbacks.set(++callbackId,callback);return callbackId;},async invoke(name,args={}){
  requests.push({name,args});
  if(name==='plugin:event|listen'){listeners.set(args.event,callbacks.get(args.handler));return 1;}
  if(name==='plugin:event|unlisten')return;
  if(name==='get_settings')return {...settings};
  if(name==='set_setting'){if(args.key.startsWith('claw_'))throw Error('protected setting');settings[args.key]=args.value;return;}
  if(name==='claw_status')return {phase:'idle',message:'尚未连接',mcpConnected:false,qqConnected:false,qqBound:false};
  if(name==='claw_action'&&['useExternal','useManaged'].includes(args.action)){settings.claw_connection_mode=args.action==='useExternal'?'external':'managed';listeners.get('settings-changed')?.({payload:{key:'claw_connection_mode',value:settings.claw_connection_mode}});return {phase:'cancelled',message:'已停止',mcpConnected:false,qqConnected:false,qqBound:false};}
  if(name==='get_agent_status')return {...status};
  if(name==='set_agent_connection'){assert.equal(args.port,43860,'preserve existing custom MCP port');status.enabled=true;status.running=true;return {...status};}
  if(name==='get_agent_config')return config;
  if(name==='test_agent_connection')return '服务可用';
  throw Error(name);
}};
const server=await createServer({configFile:false,esbuild:{jsx:'automatic'},optimizeDeps:{noDiscovery:true,include:[],entries:[]},server:{middlewareMode:true,hmr:false,watch:null},appType:'custom'});
const root=createRoot(document.getElementById('root'));
const button=label=>[...document.querySelectorAll('button')].find(b=>b.textContent.includes(label));
try{
  const {ClawSetup}=await server.ssrLoadModule('/src/onboarding/ClawSetup.tsx');
  await act(async()=>root.render(React.createElement(ClawSetup,{qq:false,onContinue:mode=>continued=mode})));
  assert.ok(button('本机已有'),'existing users get an explicit bring-your-own-agent path');
  await act(async()=>button('本机已有').click());
  assert.equal(settings.claw_connection_mode,'external');
  assert.ok(requests.some(r=>r.name==='claw_action'&&r.args.action==='useExternal'),'dedicated native action saves mode and stops only Xmission-owned setup and auto-start');
  assert.ok(!requests.some(r=>r.name==='set_setting'&&r.args.key.startsWith('claw_')),'generic settings must never bypass protected Claw configuration');
  assert.ok(!requests.some(r=>r.name==='claw_action'&&['prepare','start'].includes(r.args.action)),'existing agents never require a managed download or an AI API key');
  await act(async()=>button('开启 MCP').click());
  assert.equal(document.querySelector('[aria-label="MCP 连接配置"]').value,config);
  await act(async()=>button('复制助理初始化指引').click());
  const guide=document.querySelector('[aria-label="助理初始化指引"]').value;
  assert.ok(guide.includes('SCHEDULE.md') && guide.includes('AGENTS.md') && !guide.includes('Bearer'));
  await act(async()=>button('检测本地 MCP').click());
  assert.ok(document.body.textContent.includes('不代表 Agent 或 QQ 已连接'),'local self-check must not claim external-agent connectivity');
  await act(async()=>button('继续').click());assert.equal(continued,'external');
  await act(async()=>root.render(React.createElement(ClawSetup,{key:'reopened',qq:true,onContinue(){}})));
  assert.ok(document.body.textContent.includes('QQ 由你已有的 Agent 管理'));
  await act(async()=>button('改用 Xmission').click());
  assert.equal(settings.claw_connection_mode,'managed');
  assert.ok(button('准备并连接 QQ'));
  console.log('Existing-agent mode, saved choice, isolated cancellation, custom MCP port and truthful local checks passed.');
}finally{await act(async()=>root.unmount());await server.close();dom.window.close();}

// Owned supervisor. Credentials arrive over inherited stdin, never argv or UI.
import http from 'node:http';
import net from 'node:net';
import { spawn } from 'node:child_process';
import { randomBytes, generateKeyPairSync, createHash, createPublicKey, sign } from 'node:crypto';
import { mkdir, readFile, writeFile, rename } from 'node:fs/promises';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { buildConfig, channelReady, configuredQqTargets, publicStatus, acceptRequest, probeMcp, synchronizeQqBinding, qqOfflineMessage, QqAuthorizationError } from './claw-core.mjs';
import { initializeWorkspace } from './claw-workspace.mjs';
import { installPackages, installerEnvironment } from './claw-install.mjs';

const root = dirname(fileURLToPath(import.meta.url));
const prefix = join(root, 'packages'); const stateDir = join(root, 'state'); const workspace = join(root, 'workspace');
const configFile = join(stateDir, 'openclaw.json');
const managedHome = join(root, 'home');
let input, gateway, client, disposer, job, gatewayToken, stopping = false, activeQr = 0;
let connectionEpoch=0;
let qqTargets=[];
const operations=new Set();
let state = publicStatus({phase:'idle',message:'尚未连接'});
const wait = ms => new Promise(r => setTimeout(r, ms));
const env = () => ({
  ...installerEnvironment(process.env),
  HOME: managedHome, USERPROFILE: managedHome, OPENCLAW_HOME: managedHome,
  ...(process.platform === 'win32' ? { LOCALAPPDATA: join(managedHome,'AppData','Local'), APPDATA: join(managedHome,'AppData','Roaming') } : {}),
  OPENCLAW_STATE_DIR: stateDir, OPENCLAW_CONFIG_PATH: configFile, OPENCLAW_NO_RESPAWN: '1',
  XDG_CACHE_HOME: join(root,'cache'), DISABLE_BONJOUR: '1', EXEC_SHELL_SNAPSHOT: '0',
  ...(gatewayToken ? { OPENCLAW_GATEWAY_TOKEN: gatewayToken } : {}),
  XMISSION_MODEL_KEY: input.apiKey, XMISSION_MCP_TOKEN: input.mcp.mcp.servers.xmission.headers.Authorization.replace(/^Bearer /,''),
});
const readJson = async path => { try { return JSON.parse(await readFile(path,'utf8')); } catch(e) { if(e.code==='ENOENT') return {}; throw e; } };
async function atomicJson(path, value) { const temp = `${path}.pending`; await writeFile(temp, JSON.stringify(value,null,2), {mode:0o600}); await rename(temp,path); }
async function unusedPort() { const s = net.createServer(); await new Promise((resolve,reject)=>{s.once('error',reject);s.listen(0,'127.0.0.1',resolve);}); const port=s.address().port; await new Promise(r=>s.close(r)); return port; }
async function run(args, {npm=false, timeout=600000}={}) {
  const executable = npm ? join(dirname(process.execPath),process.platform==='win32'?'node_modules/npm/bin/npm-cli.js':'../lib/node_modules/npm/bin/npm-cli.js') : join(prefix,'node_modules/openclaw/openclaw.mjs');
  return await new Promise((resolve,reject) => {
    const child=spawn(process.execPath,[executable,...args],{cwd:root,env:npm ? installerEnvironment(process.env) : env(),windowsHide:true,stdio:['ignore','pipe','pipe']});
    operations.add(child);child.once('exit',()=>operations.delete(child));
    let output=''; child.stdout.on('data',d=>{if(output.length<1000000)output+=d.toString();}); child.stderr.resume();
    const timer=setTimeout(()=>{child.kill();reject(Error('operation timed out'));},timeout);
    child.once('error',()=>{clearTimeout(timer);reject(Error('cannot start component'));});
    child.once('exit',code=>{clearTimeout(timer);code===0?resolve(output):reject(Error(`component exited ${code}`));});
  });
}
async function install() {
  state={...state,phase:'preparing',progress:40,message:'正在下载 OpenClaw 与 QQ 组件…',error:null,mcpConnected:false,qqConnected:false};
  await mkdir(prefix,{recursive:true});
  await installPackages(prefix, args => {
    state.progress = args[0] === 'ci' ? 55 : 40;
    state.message = args[0] === 'ci' ? '正在安装并校验 OpenClaw 与 QQ 组件…' : '正在确认需要下载的组件版本…';
    return run(args, {npm:true});
  });
}
async function loadPackage(name) { return import(pathToFileURL(join(prefix,'node_modules',name, name==='@openclaw/gateway-client'?'dist/index.mjs':name==='@tencent-connect/qqbot-connector'?'dist/esm/index.js':'lib/index.js')).href); }
async function deviceIdentity() {
  const path=join(stateDir,'xmission-device.json'); const saved=await readJson(path); if(saved.privateKeyPem) return saved;
  const {privateKey,publicKey}=generateKeyPairSync('ed25519'); const publicKeyPem=publicKey.export({type:'spki',format:'pem'}).toString();
  const raw=createPublicKey(publicKeyPem).export({type:'spki',format:'der'}).subarray(-32);
  const identity={deviceId:createHash('sha256').update(raw).digest('hex'),privateKeyPem:privateKey.export({type:'pkcs8',format:'pem'}).toString(),publicKeyPem};
  await atomicJson(path,identity); return identity;
}
async function connect(token,port) {
  const { GatewayClient }=await loadPackage('@openclaw/gateway-client'); const identity=await deviceIdentity();
  return new Promise((resolve,reject)=>{
    // First-run plugin loading can exceed 90 seconds before websocket handshakes become available.
    // The owned supervisor remains cancellable throughout this readiness wait.
    const owner = gateway;
    function cleanup() { clearTimeout(timer); owner.removeListener('exit', exited); owner.removeListener('error', exited); }
    function exited() { cleanup(); reject(Error('gateway stopped during startup')); }
    const timer=setTimeout(()=>{cleanup();reject(Error('gateway readiness timeout'));},180000);
    if (owner.exitCode !== null || owner.signalCode !== null) { exited(); return; }
    owner.once('exit', exited); owner.once('error', exited);
    client=new GatewayClient({url:`ws://127.0.0.1:${port}`,token,clientName:'cli',clientDisplayName:'Xmission',clientVersion:'0.67.0',mode:'cli',role:'operator',scopes:['operator.admin'],deviceIdentity:identity,
      hostDeps:{signDevicePayload:(pem,payload)=>sign(null,Buffer.from(payload),pem).toString('base64url'),publicKeyRawBase64UrlFromPem:pem=>createPublicKey(pem).export({type:'spki',format:'der'}).subarray(-32).toString('base64url')},
      onHelloOk:()=>{connectionEpoch++;cleanup();resolve();if(!job&&state.phase==='ready')void probe().catch(()=>{state.mcpConnected=false;state.error='连接恢复后检查暂未通过，可以重新检查连接。';});},onConnectError:()=>{},onClose:()=>{connectionEpoch++;state.mcpConnected=false;state.qqConnected=false;if(!stopping)state.message='书记连接暂时中断，正在尝试恢复…';}});
    client.start();
  });
}
async function stopGateway() {
  stopping=true; disposer?.();disposer=undefined;activeQr++;state.qrDataUrl=null;
  if(client){await client.stopAndWait({timeoutMs:3000});client=undefined;}
  if(gateway && gateway.exitCode===null){const child=gateway;child.kill();await Promise.race([new Promise(r=>child.once('exit',r)),wait(5000)]);if(child.exitCode===null)child.kill('SIGKILL');}
  gateway=undefined;state={...state,phase:'stopped',mcpConnected:false,qqConnected:false,message:'书记已停止值班'};stopping=false;
}
async function probe() {
  const epoch=connectionEpoch;
  try {
  if(!client || !gateway || gateway.exitCode!==null){state.mcpConnected=false;state.qqConnected=false;return;}
  await client.request('health',{});
  // An actual OpenClaw MCP client discovery, rather than a saved-config assertion.
  const diagnosis=await run(['mcp','probe','xmission','--json'],{timeout:45000});
  const raw=JSON.parse(diagnosis.slice(diagnosis.indexOf('{')));
  state.mcpConnected=raw.servers?.xmission?.tools>0 && raw.diagnostics?.length===0;
  if(!state.mcpConnected) throw Error('MCP probe did not verify');
  const channels=await client.request('channels.status',{probe:true}); state.qqConnected=channelReady(channels,qqTargets);
  if(epoch!==connectionEpoch||!client.connected)throw Error('connection changed during probe');
  state.phase='ready';state.progress=100;state.error=state.qqBound&&!state.qqConnected?qqOfflineMessage(channels,qqTargets):null;state.message=state.qqConnected?'书记、任务账簿与 QQ 都已连接':state.qqBound?'任务工具已连接，QQ 仍未在线':'书记已接通，Xmission 任务工具已验证';
  }catch(e){state.mcpConnected=false;state.message='任务账簿的连接检查未通过';state.error='请检查 Xmission 的本地连接，或重新连接书记。';throw e;}
}
async function waitForQq() {
  if (!state.qqBound || state.qqConnected) return;
  state={...state,phase:'starting',progress:97,message:'QQ 授权已保存，正在连接机器人通道…',error:null};
  let last;
  for (let n=0;n<45;n++) {
    if (!gateway || gateway.exitCode!==null) throw Error('QQ gateway stopped');
    try { last=await client.request('channels.status',{probe:true}); if(channelReady(last,qqTargets)){state={...state,phase:'ready',progress:100,qqConnected:true,error:null,message:'QQ 机器人已在线，可以在 QQ 发一句话试试'};return;} } catch {}
    await wait(2000);
  }
  state={...state,phase:'ready',progress:100,qqConnected:false,message:'任务工具已连接，QQ 仍未在线',error:qqOfflineMessage(last,qqTargets)};
}
async function start(prepare, targetIds) {
  await mkdir(join(root,'cache'),{recursive:true});
  await mkdir(managedHome,{recursive:true,mode:0o700});
  await stopGateway(); await install();
  state={...state,phase:'starting',progress:70,error:null,message:'正在保存 AI 与任务工具配置…'};
  await mkdir(stateDir,{recursive:true});await initializeWorkspace(workspace);
  // Fix first-start canonical-path identity on native Windows without changing upstream code.
  await mkdir(join(stateDir,'state'),{recursive:true});
  try{await writeFile(join(stateDir,'state','openclaw.sqlite'),'',{flag:'wx',mode:0o600});}catch(e){if(e.code!=='EEXIST')throw e;}
  const previous=await readJson(configFile); const token=previous.gateway?.auth?.token ?? randomBytes(32).toString('hex'); const port=await unusedPort();
  gatewayToken=token;
  const config=buildConfig(input,previous,token,workspace,port);
  config.plugins.load={paths:[join(prefix,'node_modules/@tencent-connect/openclaw-qqbot')]};
  await atomicJson(configFile,config);
  qqTargets = targetIds ?? configuredQqTargets(config.channels?.qqbot);
  state.qqBound = qqTargets.length > 0;
  state={...state,progress:85,message:'正在启动 OpenClaw 服务…'};
  gateway=spawn(process.execPath,[join(prefix,'node_modules/openclaw/openclaw.mjs'),'gateway','run','--port',String(port),'--bind','loopback'],{cwd:root,env:env(),windowsHide:true,stdio:['ignore','pipe','pipe']});
  const owner=gateway;
  gateway.stdout.resume();gateway.stderr.resume();gateway.once('error',()=>{if(owner===gateway)state={...state,phase:'error',message:'无法启动书记',error:'请重新准备运行环境',mcpConnected:false};});
  gateway.once('exit',code=>{if(owner===gateway&&!stopping){state={...state,phase:'error',message:'书记已离线',error:`后台运行结束（${code ?? '已终止'}），可重新连接`,mcpConnected:false,qqConnected:false};}});
  await connect(token,port);state={...state,progress:92,message:'正在验证 Xmission 任务工具连接…'};await probe();await waitForQq();
}
function launch(prepare) {
  if(job)return;job=start(prepare).catch(async()=>{
    const progress = state.progress ?? 0;
    const detail = progress < 70 ? '组件安装未完成。请检查网络和磁盘空间，再点准备或重连。'
      : progress < 85 ? '无法初始化本地工作区或保存配置。请检查应用数据目录的写入权限和磁盘空间。'
      : progress < 92 ? 'OpenClaw 服务未能启动，请重新连接。' : '任务工具连接检查未通过，请检查 Xmission 本地 MCP 服务后重连。';
    await stopGateway();state={...state,phase:'error',progress:null,message:'配置没有完成',error:detail};
  }).finally(()=>{job=undefined;});
  state={...state,phase:prepare?'preparing':'starting',progress:prepare?40:70,error:null,message:prepare?'正在下载 OpenClaw 与 QQ 组件…':'正在同步配置并连接…'};
}
async function qr() {
  if(!state.mcpConnected)throw Error('connect first');disposer?.();const generation=++activeQr;
  const {startQrConnect}=await loadPackage('@tencent-connect/qqbot-connector');const qrcode=(await loadPackage('qrcode')).default;
  if (generation !== activeQr) return;
  state.error=null;state.qrDataUrl=null;state.message='正在获取 QQ 二维码…';
  let imageVersion=0;
  disposer=startQrConnect({
    onQrDisplayed:url=>{const version=++imageVersion;void qrcode.toDataURL(url,{width:300,margin:2,errorCorrectionLevel:'M'}).then(data=>{if(generation===activeQr && version===imageVersion){state.qrDataUrl=data;state.message='请用手机 QQ 扫码并确认';}}).catch(()=>{if(generation===activeQr && version===imageVersion)state.error='二维码生成失败，请刷新二维码。';});},
    onQrExpired:()=>{imageVersion++;if(generation===activeQr){state.qrDataUrl=null;state.message='二维码已过期，正在更新…';}},
    onFailure:()=>{imageVersion++;if(generation===activeQr){state.qrDataUrl=null;state.error='QQ 授权没有完成，可以重新获取二维码。';}},
    onSuccess:credentials=>{
      if(generation!==activeQr||job)return;imageVersion++;state.qrDataUrl=null;
      state={...state,phase:'starting',progress:70,error:null,message:'正在保存 QQ 授权并启动机器人…'};
      let saved=false;
      job=synchronizeQqBinding(credentials,{stop:stopGateway,read:()=>readJson(configFile),save:config=>atomicJson(configFile,config),saved:()=>{saved=true;state.qqBound=true;},start:ids=>start(false,ids)}).catch(error=>{
        state={...state,phase:'error',progress:null,qqConnected:false,message:'QQ 连接没有完成',error:error instanceof QqAuthorizationError?error.message:saved?'QQ 授权已保存，启动未完成。请重新连接 QQ。':'本次 QQ 授权未能写入，请检查磁盘空间和目录权限后重新扫码。'};
      }).finally(()=>{job=undefined;});
    },
  },{displayQrCodeToConsole:false,source:'openclaw'});
}
process.stdin.setEncoding('utf8');let buffer='';
process.stdin.on('data',data=>{if(input)return;buffer+=data;const split=buffer.indexOf('\n');if(split<0)return;input=JSON.parse(buffer.slice(0,split));buffer='';void boot();});
function shutdown(){for(const child of operations)child.kill();void stopGateway().finally(()=>process.exit(0));}
process.stdin.on('end',shutdown);
process.on('SIGTERM',shutdown);
let monitoring=false;
const healthTimer=setInterval(()=>{
  if(job||monitoring||state.phase!=='ready'||!client)return;monitoring=true;const owner=client,epoch=connectionEpoch;
  void Promise.allSettled([owner.request('health',{}),probeMcp(input.mcp.mcp.servers.xmission),owner.request('channels.status',{probe:false})]).then(([health,mcp,qq])=>{
    if(owner!==client||epoch!==connectionEpoch||!owner.connected||job||state.phase!=='ready')return;
    state.mcpConnected=health.status==='fulfilled'&&mcp.status==='fulfilled'&&mcp.value;
    state.qqConnected=qq.status==='fulfilled'&&channelReady(qq.value,qqTargets);
    if(!state.mcpConnected){state.message='任务账簿暂时离线';state.error='可以重新连接书记，恢复 Xmission 的任务工具。';}
    else if (!disposer){state.error=state.qqBound&&!state.qqConnected?qqOfflineMessage(qq.status==='fulfilled'?qq.value:null,qqTargets):null;state.message=state.qqConnected?'书记、任务账簿与 QQ 都已连接':state.qqBound?'任务工具已连接，QQ 仍未在线':'书记已接通，Xmission 任务工具已验证';}
  }).finally(()=>{monitoring=false;});
},15000);healthTimer.unref();
async function boot(){
  const server=http.createServer(async(req,res)=>{
    const port=server.address().port;
    if(!acceptRequest(req,input.controlToken,port)){res.writeHead(403);res.end();return;}
    try{
      if(req.method==='GET' && req.url==='/status'){res.setHeader('Content-Type','application/json');res.end(JSON.stringify(publicStatus(state)));return;}
      if(req.method!=='POST'||req.url!=='/action'){res.writeHead(404);res.end();return;}
      let body='';for await(const piece of req){body+=piece;if(body.length>200000)throw Error('body too large');}const payload=JSON.parse(body);
      if(payload.input){input={...input,...payload.input};}
      switch(payload.action){case'prepare':launch(true);break;case'start':launch(false);break;case'stop':if(job)throw Error('preparing');await stopGateway();break;case'qr':if(job)throw Error('preparing');await qr();break;case'cancelQr':activeQr++;disposer?.();disposer=undefined;state.qrDataUrl=null;break;case'check':if(job)throw Error('preparing');await probe();break;default:throw Error('unknown action');}
      res.setHeader('Content-Type','application/json');res.end(JSON.stringify(publicStatus(state)));
    }catch{res.writeHead(400,{'Content-Type':'application/json'});res.end(JSON.stringify({error:'操作未完成，请检查连接状态后重试。'}));}
  });
  server.listen(0,'127.0.0.1',()=>{process.stdout.write(JSON.stringify({port:server.address().port})+'\n');});
}

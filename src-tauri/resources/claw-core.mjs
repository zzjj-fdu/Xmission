export const versions = Object.freeze({ openclaw: '2026.9.9', client: '2026.9.9', qqbot: '2.0.4', connector: '1.2.0', qr: '1.5.4' });
export function buildConfig(input, previous, token, workspace, port) {
  const next = structuredClone(previous ?? {});
  const endpoint=input.baseUrl.replace(/\/$/,'');const responses=endpoint.endsWith('/responses');
  next.gateway = { ...next.gateway, mode: 'local', bind: 'loopback', port, auth: { mode: 'token', token }, reload: { mode: 'hybrid' } };
  next.models = { ...next.models, mode: 'merge', providers: { ...next.models?.providers, xmission: { baseUrl: responses?endpoint.slice(0,-10):endpoint, apiKey: '${XMISSION_MODEL_KEY}', api: responses?'openai-responses':'openai-completions', models: [{ id: input.model, name: input.model, input: ['text'], contextWindow: 32768, maxTokens: 4096 }] } } };
  next.agents = { ...next.agents, defaults: { ...next.agents?.defaults, workspace, skipBootstrap: true, model: { primary: `xmission/${input.model}` } } };
  next.tools = { ...next.tools, fs: { ...next.tools?.fs, workspaceOnly: true }, deny: [...new Set([...(next.tools?.deny ?? []), 'group:runtime', 'gateway'])] };
  const servers=structuredClone(input.mcp.mcp.servers);
  servers.xmission.headers={...servers.xmission.headers,Authorization:'Bearer ${XMISSION_MCP_TOKEN}'};
  next.mcp = { ...next.mcp, servers: { ...next.mcp?.servers, ...servers } };
  next.plugins = { ...next.plugins, allow: [...new Set([...(next.plugins?.allow ?? []).filter(id=>id!=='qqbot'), 'openclaw-qqbot'])] };
  const qq = next.channels?.qqbot;
  if (qq) {
    qq.groupPolicy ??= 'disabled';
    for (const account of Object.values(qq.accounts ?? {})) account.groupPolicy ??= 'disabled';
  }
  return next;
}
export function configuredQqTargets(channel) {
  if (!channel || channel.enabled === false) return [];
  const accounts = { ...channel.accounts };
  if (channel.appId) accounts.default = channel;
  const ids = Object.keys(accounts).filter(id => accounts[id]?.enabled !== false && accounts[id]?.appId && accounts[id]?.clientSecret);
  return ids.includes(channel.defaultAccount) ? [channel.defaultAccount] : ids;
}
export function channelReady(raw, targetIds = []) {
  const accounts = raw?.channelAccounts?.qqbot;
  if (!Array.isArray(accounts)) return false;
  const online = a => a.connected === true && a.running === true;
  return targetIds.length ? targetIds.every(id => accounts.some(a => a.accountId === id && online(a))) : accounts.some(online);
}
export function qqOfflineMessage(raw, targetIds = []) {
  const accounts = raw?.channelAccounts?.qqbot;
  const error = Array.isArray(accounts) ? accounts.filter(a => !targetIds.length || targetIds.includes(a.accountId)).map(a => String(a.lastError ?? '')).join(' ') : '';
  if (/401|403|secret|credential|unauthori|鉴权|凭据|授权/i.test(error)) return 'QQ 授权未通过，请重新扫码授权后再连接。';
  if (/network|timeout|fetch|socket|dns|econn|tls|网络|超时/i.test(error)) return 'QQ 网络连接未成功，请检查网络后重新连接。';
  return 'QQ 授权已保存，但机器人尚未在线。可以重新连接 QQ，无需重新下载。';
}
export class QqAuthorizationError extends Error {}
export async function synchronizeQqBinding(credentials, {stop, read, save, saved, start}) {
  if (!Array.isArray(credentials) || !credentials.length) throw new QqAuthorizationError('没有收到 QQ 授权，请重新扫码。');
  for (const c of credentials) {
    const id = c?.appId;
    if (typeof id !== 'string' || !/^[a-zA-Z0-9_-]+$/.test(id) || id === 'default' || id === 'prototype' || Object.hasOwn(Object.prototype,id) || typeof c.appSecret !== 'string' || !c.appSecret.trim()) {
      throw new QqAuthorizationError('QQ 没有返回完整的机器人凭据，请重新扫码。');
    }
    if (typeof c.userOpenid !== 'string' || !c.userOpenid.trim() || c.userOpenid.trim() === '*') throw new QqAuthorizationError('QQ 没有返回扫码用户的身份，无法限定只有你可访问任务。请重新扫码。');
  }
  // Stop only the Xmission-owned gateway; avoid native Windows hot-reload races.
  // The old configuration stays untouched until atomic persistence succeeds.
  await stop();
  const previous = await read();
  const next = structuredClone(previous);
  next.channels ??= {}; next.channels.qqbot ??= {};
  next.channels.qqbot.enabled = true;
  next.channels.qqbot.accounts = {...next.channels.qqbot.accounts};
  const qq = next.channels.qqbot;
  const targets = new Set();
  for (const c of credentials) {
    const named = Object.entries(qq.accounts).find(([, a]) => a.appId === c.appId);
    const first = !qq.appId && !Object.keys(qq.accounts).length;
    const id = qq.appId === c.appId || first ? 'default' : (named?.[0] ?? c.appId);
    const account = id === 'default' ? qq : (qq.accounts[id] ??= {});
    Object.assign(account, {enabled:true,appId:c.appId,clientSecret:c.appSecret,dmPolicy:'allowlist',groupPolicy:'disabled',allowFrom:[c.userOpenid.trim()]});
    targets.add(id);
  }
  const ids = [...targets];
  qq.defaultAccount = ids[0];
  await save(next); saved(); await start(ids);
}
export function publicStatus(s) {
  return { phase: s.phase ?? 'idle', message: s.message ?? '尚未连接', mcpConnected: s.mcpConnected === true, qqConnected: s.qqConnected === true, qqBound: s.qqBound === true, qrDataUrl: s.qrDataUrl ?? null, error: s.error ?? null, progress: Number.isFinite(s.progress) ? Math.max(0,Math.min(100,s.progress)) : null };
}
export function acceptRequest(req, secret, port) {
  return !req.headers.origin && req.headers.host === `127.0.0.1:${port}` && req.headers.authorization === `Bearer ${secret}`;
}
export async function probeMcp(server,fetcher=fetch){
  try{
    const url=new URL(server.url);if(url.hostname!=='127.0.0.1')return false;
    const headers={'Content-Type':'application/json',Accept:'application/json, text/event-stream',...server.headers};
    const rpc=async(method,params,id)=>{const response=await fetcher(server.url,{method:'POST',headers,redirect:'error',signal:AbortSignal.timeout(6000),body:JSON.stringify({jsonrpc:'2.0',id,method,params})});if(!response.ok)throw Error('MCP unavailable');const raw=await response.json();if(raw.error||!raw.result)throw Error('Invalid MCP response');return raw.result;};
    const initialized=await rpc('initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'Xmission supervisor',version:'0.67.0'}},1);
    if(!initialized.protocolVersion)return false;headers['MCP-Protocol-Version']=initialized.protocolVersion;
    const result=await rpc('tools/list',{},2);return Array.isArray(result.tools)&&result.tools.some(t=>typeof t.name==='string'&&t.name.startsWith('xmission_'));
  }catch{return false;}
}

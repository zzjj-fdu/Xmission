import { useEffect, useRef, useState } from 'react';
import { clawAction, clawStatus, type ClawStatus } from './api';
import { getSetting } from '../api/settings';
import { ExistingAgentSetup } from './ExistingAgentSetup';
export function ClawSetup({ qq, onContinue }: { qq: boolean; onContinue: (mode?: 'managed' | 'external') => void }) {
  const [status, setStatus] = useState<ClawStatus>(); const [error, setError] = useState(''); const [busy, setBusy] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const revision = useRef(0); const mounted = useRef(true); const actionPending = useRef(false);
  const scanWhenReady = useRef(false);
  const [external, setExternal] = useState(false);
  useEffect(() => { let active = true; void getSetting('claw_connection_mode').then(mode => { if (active) setExternal(mode === 'external'); }).catch(() => {}); return () => { active = false; }; }, []);
  useEffect(() => {
    let active = true, polling = false; mounted.current = true;
    const poll = () => {
      if (polling || actionPending.current) return;
      polling = true; const version = revision.current;
      void clawStatus().then(s => { if (active && version === revision.current) setStatus(s); }).catch(e => { if (active && version === revision.current) setError(String(e)); }).finally(() => { polling = false; });
    };
    poll(); const timer = window.setInterval(poll, 800);
    return () => { active = false; mounted.current = false; scanWhenReady.current = false; revision.current++; window.clearInterval(timer); if (qq) void clawAction('cancelQr').catch(() => {}); };
  }, [qq]);
  async function act(action: Parameters<typeof clawAction>[0]) {
    if (actionPending.current) return; actionPending.current = true; const version = ++revision.current; setBusy(true); setError('');
    try { const s = await clawAction(action); if (mounted.current && version === revision.current) setStatus(s); } catch (e) { scanWhenReady.current = false; if (mounted.current && version === revision.current) setError(String(e)); } finally { actionPending.current = false; if (mounted.current) setBusy(false); }
  }
  const preparing = status?.phase === 'preparing' || status?.phase === 'starting';
  const stopping = cancelling || status?.phase === 'cancelling';
  useEffect(() => {
    if (status?.phase === 'error' || status?.phase === 'cancelled') scanWhenReady.current = false;
    if (qq && !external && scanWhenReady.current && status?.mcpConnected && !preparing && !busy && !actionPending.current) {
      scanWhenReady.current = false;
      if (!status.qqBound && !status.qqConnected) void act('qr');
    }
  }, [status, qq, external, preparing, busy]);
  async function chooseMode(mode: 'managed' | 'external') {
    if (actionPending.current || stopping) return;
    actionPending.current = true; ++revision.current; setBusy(true); setError(''); scanWhenReady.current = false;
    try {
      if (mode === 'external') {
        const cancelled = await clawAction('useExternal');
        if (cancelled.error || cancelled.phase !== 'cancelled') throw Error(cancelled.error || '正在停止自动配置，请稍后重试');
        setStatus(cancelled);
      } else { setStatus(await clawAction('useManaged')); }
      if (mounted.current) setExternal(mode === 'external');
    } catch (e) { if (mounted.current) setError(String(e)); }
    finally { actionPending.current = false; if (mounted.current) setBusy(false); }
  }
  async function cancel(leave = false) {
    if (actionPending.current || stopping) return;
    actionPending.current = true; scanWhenReady.current = false; const version = ++revision.current; setCancelling(true); setError('');
    try {
      const s = await clawAction('cancel');
      if (mounted.current && version === revision.current) { setStatus(s); if (leave && s.phase === 'cancelled' && !s.error) onContinue(); }
    } catch (e) { if (mounted.current && version === revision.current) setError(String(e)); }
    finally { actionPending.current = false; if (mounted.current) setCancelling(false); }
  }
  const progress = status?.progress;
  if (external) return <div className="inn-setup-card"><ExistingAgentSetup onContinue={() => onContinue('external')} />{qq && <p className="inn-note">QQ 由你已有的 Agent 管理，请在它的 QQ 通道里完成登录。</p>}<div className="inn-row"><button disabled={busy} onClick={() => void chooseMode('managed')}>改用 Xmission 自动配置</button></div>{error && <p role="alert" className="inn-error">{error}</p>}</div>;
  return <div className="inn-setup-card"><small>{qq ? '信箱 · QQ 联络' : '柜台 · 接通书记'}</small><h2>{qq ? '离开柜台，也能捎句话。' : '让书记在这里值班。'}</h2>
    {!qq && <button disabled={busy || stopping} onClick={() => void chooseMode('external')}>本机已有 OpenClaw / Agent · 手动连接 MCP</button>}
    <p>{qq ? '用手机 QQ 扫码，绑定你的机器人。之后可以在 QQ 上记录和查询 Xmission 任务。' : 'OpenClaw 会在后台运行，连接 Xmission 的任务工具，并使用刚才保存的 AI 配置。首次需要下载运行环境。'}</p>
    {!qq && <div className="inn-service-list"><span>AI 配置　→　OpenClaw</span><span>任务账簿　→　Xmission MCP</span><span>后台值班　→　随应用启动</span></div>}
    {qq && status?.qrDataUrl && <div className="inn-qr"><img src={status.qrDataUrl} alt="使用手机 QQ 扫描此二维码" /><span>请在手机 QQ 上完成确认</span></div>}
    <p role="status" className={status?.mcpConnected ? 'inn-success' : 'inn-note'}>{status?.message ?? '正在读取连接状态…'}</p>
    {(preparing || stopping || status?.mcpConnected) && <div className="inn-claw-progress">
      <div><span>{stopping ? '正在取消…' : '配置进度'}</span><span>{progress != null ? `${progress}%` : '准备中'}</span></div>
      <div className="inn-claw-progress-track" role="progressbar" aria-label="OpenClaw 配置进度" aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress ?? undefined} aria-valuetext={status?.message}><span style={{ width: `${progress ?? 5}%` }} /></div>
    </div>}
    {(error || status?.error) && <p className="inn-error" role="alert">{error || status?.error}</p>}
    {status?.qqBound && !status.qqConnected && qq && <p className="inn-note">账号已绑定，正在检查机器人通道。绑定和实际在线是两个状态。</p>}
    <div className="inn-row">
      {!qq && <button className="inn-primary" disabled={busy || preparing || stopping} onClick={() => void act(status?.mcpConnected || status?.phase === 'stopped' ? 'start' : 'prepare')}>{preparing ? '正在准备…' : status?.mcpConnected ? '同步配置并重新连接' : '一键准备并连接'}</button>}
      {(preparing || stopping) && <button disabled={busy || stopping} onClick={() => void cancel()}>{stopping ? '正在取消…' : '取消配置'}</button>}
      {qq && !status?.qqConnected && <button className="inn-primary" disabled={busy || preparing || stopping || !status} onClick={() => {
        if (status?.qqBound) void act('start');
        else if (status?.mcpConnected) void act('qr');
        else { scanWhenReady.current = true; void act('prepare'); }
      }}>{preparing ? '正在连接…' : busy ? '正在处理…' : status?.qqBound ? '重新连接 QQ' : !status?.mcpConnected ? '准备并连接 QQ' : status?.qrDataUrl ? '刷新二维码' : '显示 QQ 二维码'}</button>}
      {qq && status?.qqBound && <button disabled={busy || preparing || stopping || !status?.mcpConnected} onClick={()=>void act('check')}>检查连接</button>}
      {qq && status?.qqBound && !status.qqConnected && !preparing && status.mcpConnected && <button disabled={busy} onClick={() => void act('qr')}>重新扫码授权</button>}
      {(qq ? status?.qqConnected : status?.mcpConnected) && <button className="inn-primary" onClick={() => onContinue('managed')}>继续</button>}
      <button disabled={busy || stopping} onClick={() => onContinue('managed')}>稍后连接{preparing ? '（后台继续）' : ''}</button>
    </div>
    {qq && !status?.mcpConnected && <p className="inn-note">{preparing ? '后台正在准备，完成后可继续扫码。现在也可以离开，稍后从设置回来。' : '点击上方按钮可继续准备，无需返回或重新安装。'}</p>}
    {!qq && <p className="inn-note">关闭主窗口后继续托盘值班，完整退出 Xmission 时结束。配置保存在应用专属目录。</p>}
  </div>;
}

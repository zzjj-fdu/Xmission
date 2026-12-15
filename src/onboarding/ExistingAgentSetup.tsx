import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import assistantManual from '../../src-tauri/resources/claw-assistant.md?raw';

const workspaceGuide = '请把以下 Xmission 助理规则合并到你自己的工作区。每个注释标出文件名，文件都放在工作区根目录。保留已有身份和用户偏好，只补充缺项，遇到冲突先问我。创建 memory/ 目录，按本地日期记日记。初始化时不要创建任务、订阅推送或改动账号凭据。\n\n' + assistantManual;

interface AgentStatus { enabled: boolean; running: boolean; endpoint: string; error: string | null; toolCount: number }
export function ExistingAgentSetup({ onContinue }: { onContinue: () => void }) {
  const [status, setStatus] = useState<AgentStatus>();
  const [config, setConfig] = useState('');
  const [showGuide, setShowGuide] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState('');
  const [error, setError] = useState('');
  useEffect(() => { let active = true; void invoke<AgentStatus>('get_agent_status').then(s => { if (active) setStatus(s); }).catch(e => { if (active) setError(String(e)); }); return () => { active = false; }; }, []);
  async function configure() {
    setBusy(true); setError(''); setMessage('');
    try {
      const current = await invoke<AgentStatus>('get_agent_status');
      const port = Number(new URL(current.endpoint).port);
      const next = await invoke<AgentStatus>('set_agent_connection', { enabled: true, port });
      setStatus(next);
      const value = await invoke<string>('get_agent_config'); setConfig(value);
      try { await navigator.clipboard.writeText(value); setMessage('MCP 配置已复制，合并到现有 Agent 的 MCP 设置即可。'); }
      catch { setMessage('连接配置已准备好，请从下方配置框复制。'); }
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function check() {
    setBusy(true); setError('');
    try { await invoke<string>('test_agent_connection'); setStatus(await invoke<AgentStatus>('get_agent_status')); setMessage('Xmission 的本地 MCP 服务可访问。请再让你的 Agent 查询一次任务，确认它已接入。'); }
    catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  return <><small>已有 Agent · MCP 连接</small><h2>接上你自己的 Agent。</h2>
    <p>使用本机已有的 OpenClaw 或其他支持 MCP 的 Agent，不另外下载安装。你原来的模型、机器人和配置都由你自行管理。</p>
    <ol className="inn-note"><li>开启 Xmission 本地 MCP，并复制连接配置。</li><li>将配置合并到现有 Agent 的 MCP 设置，按它的要求重新加载。</li><li>保持 Xmission 开启，让 Agent 查询一次任务列表。</li></ol>
    <p className="inn-note">QQ 请在已有 Agent 中配置。下方检测只检查 Xmission 本地服务，不代表 Agent 或 QQ 已连接。</p>
    <div className="inn-row"><button className="inn-primary" disabled={busy || !status} onClick={() => void configure()}>{busy ? '正在处理…' : config ? '重新复制 MCP 配置' : '开启 MCP 并复制配置'}</button><button disabled={busy || !status?.running} onClick={() => void check()}>检测本地 MCP</button><button disabled={busy} onClick={onContinue}>继续</button></div>
    {config && <textarea className="inn-mcp-config" aria-label="MCP 连接配置" readOnly value={config} onFocus={event => event.currentTarget.select()} spellCheck={false} />}
    {status?.running && <button onClick={async () => {
      setError('');
      try { await navigator.clipboard.writeText(workspaceGuide); setShowGuide(false); setMessage('已复制助理初始化指引。把它交给已有 Agent，可合并到原工作区。'); }
      catch { setShowGuide(true); setMessage('请复制下方初始化指引，交给已有 Agent。'); }
    }}>复制助理初始化指引</button>}
    {showGuide && <textarea className="inn-mcp-config" aria-label="助理初始化指引" readOnly value={workspaceGuide} onFocus={event => event.currentTarget.select()} />}
    {message && <p role="status" className="inn-note">{message}</p>}{error && <p role="alert" className="inn-error">{error}</p>}
  </>;
}

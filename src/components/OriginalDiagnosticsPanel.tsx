import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { JrpgButton } from './JrpgButton'
import { QuestPanel } from './QuestPanel'
import { activeTheme } from '../themes'

type Event = {
  at: number
  window: string
  module: string
  step: string
  requestId: string
  elapsedMs: number
  result: 'started' | 'ok' | 'error'
  errorCode: string | null
}

type Snapshot = { schema: number; product: string; lostEvents: number; events: Event[] }
const results = { started: '开始', ok: '成功', error: '失败' }

export function OriginalDiagnosticsPanel() {
  const [snapshot, setSnapshot] = useState<Snapshot>()
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState(false)

  async function refresh() {
    setBusy(true)
    setFailure(false)
    try { setSnapshot(await invoke<Snapshot>('original_diagnostics_recent')) }
    catch { setFailure(true) }
    finally { setBusy(false) }
  }
  function download() {
    if (!snapshot) return
    const url = URL.createObjectURL(new Blob([JSON.stringify(snapshot, null, 2)], { type: 'application/json' }))
    const link = document.createElement('a')
    link.href = url
    link.download = 'xmission-diagnostics.json'
    link.click()
    window.setTimeout(() => URL.revokeObjectURL(url), 2000)
  }

  return <QuestPanel className="xm-settings-section">
    <h2 style={{ color: activeTheme.colors.accent, fontFamily: activeTheme.font.display, fontSize: 12, marginTop: 0 }}>运行诊断</h2>
    <p style={{ color: activeTheme.colors.textMuted, lineHeight: 1.7 }}>保留近期操作的结果和错误码，方便排查问题。诊断记录保存在本机。</p>
    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
      <JrpgButton disabled={busy} onClick={() => { void refresh() }}>{busy ? '正在读取…' : snapshot ? '刷新记录' : '查看记录'}</JrpgButton>
      {snapshot && <JrpgButton variant="ghost" onClick={download}>导出 JSON</JrpgButton>}
    </div>
    {failure && <p role="alert">暂时无法读取运行诊断，请稍后重试。</p>}
    {snapshot && <div>
      <p role="status">{snapshot.events.length ? '显示最近 '+Math.min(snapshot.events.length, 60)+' 条记录。' : '目前没有诊断记录。'}{snapshot.lostEvents > 0 && ' 本次运行有 '+snapshot.lostEvents+' 条记录未保存。'}</p>
      <ul aria-label="近期诊断记录" style={{ maxHeight: 260, overflowY: 'auto', paddingLeft: 20, overflowWrap: 'anywhere' }}>
        {snapshot.events.slice(-60).reverse().map((entry, index) => <li key={entry.requestId+'-'+index} style={{ marginBottom: 10, lineHeight: 1.6 }}>
          <time dateTime={new Date(entry.at).toISOString()}>{new Date(entry.at).toLocaleString('zh-CN', { hour12: false })}</time>
          {'　'+entry.window+' / '+entry.module+' / '+entry.step}
          <br/>{results[entry.result]+'　'+entry.elapsedMs+' ms'+(entry.errorCode ? '　'+entry.errorCode : '')}
          <br/><span style={{ color: activeTheme.colors.textMuted }}>请求号 {entry.requestId}</span>
        </li>)}
      </ul>
    </div>}
  </QuestPanel>
}

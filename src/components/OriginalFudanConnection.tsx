import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { QuestPanel } from './QuestPanel'
import { CanvasSchoolLogin } from './CanvasSchoolLogin'
import './OriginalFudanConnection.css'

type CanvasStatus = {
  connected: boolean
  running?: boolean
  lastSuccess?: number | null
  lastError?: string | null
  needsLogin?: boolean
  fileFailureCount?: number
}

const readStatus = () => invoke<CanvasStatus>('canvas_sync_request', { request: { type: 'status' } })

function statusText(status: CanvasStatus | undefined, unavailable: boolean) {
  if (unavailable) return '暂时无法确认连接状态'
  if (!status) return '正在读取连接'
  if (status.needsLogin) return '校方会话已过期'
  if (!status.connected) return '尚未连接'
  if (status.running) return '正在同步'
  if (status.lastError) return '同步暂时中断，后台会重试'
  if (status.fileFailureCount) return '部分附件尚未保存'
  if (!status.lastSuccess) return '正在准备首次同步'
  return '自动同步已开启'
}

export function OriginalFudanConnection() {
  const [status, setStatus] = useState<CanvasStatus>()
  const [unavailable, setUnavailable] = useState(false)
  const [revision, setRevision] = useState(0)

  useEffect(() => {
    let alive = true
    let version = 0
    const refresh = async () => {
      const current = ++version
      try {
        const next = await readStatus()
        if (alive && current === version) {
          setStatus(next)
          setUnavailable(false)
        }
      } catch {
        if (alive && current === version) setUnavailable(true)
      }
    }
    const subscriptions = ['canvas-sync-changed', 'fudan-connection-changed'].map(event =>
      listen(event, () => void refresh()).catch(() => undefined))
    void Promise.all(subscriptions).then(() => { if (alive) void refresh() })
    const timer = window.setInterval(() => void refresh(), 60_000)
    return () => {
      alive = false
      window.clearInterval(timer)
      for (const subscription of subscriptions) void subscription.then(stop => stop?.())
    }
  }, [revision])

  return <QuestPanel className="xm-settings-section">
    <section className="campus-connection-panel" aria-labelledby="campus-connection-title">
      <h3 id="campus-connection-title">Canvas 连接</h3>
      <p role="status">{statusText(status, unavailable)}</p>
      <CanvasSchoolLogin settings connectionStatus={unavailable ? undefined : status?.connected}
        reconnect={Boolean(!unavailable && status?.needsLogin)}
        onConnected={() => {
          setStatus({ connected: true })
          setUnavailable(false)
          setRevision(value => value + 1)
        }}
        onDisconnected={() => {
          setStatus({ connected: false })
          setUnavailable(false)
          setRevision(value => value + 1)
        }}/>
    </section>
  </QuestPanel>
}

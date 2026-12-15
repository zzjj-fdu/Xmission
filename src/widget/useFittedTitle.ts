import { useEffect, useRef, useState } from 'react'
import { summarizeTaskForWidget } from '../api/llm'

const cache = new Map<string, string>()
type Request = { subscribers: Set<() => boolean>; result: Promise<string> }
const pending = new Map<string, Request>()
let queue = Promise.resolve()

// Share work between the recommendation and the original task row.
function requestTitle(title: string, budget: number, key: string, needed: () => boolean, fits: (text: string) => boolean) {
  const existing = pending.get(key)
  if (existing) {
    existing.subscribers.add(needed)
    return existing.result
  }
  const subscribers = new Set([needed])
  const stillVisible = () => [...subscribers].some(active => active())
  const result = queue.then(async () => {
    if (!stillVisible()) return ''
    let short = (await summarizeTaskForWidget(title, '', budget)).trim()
    if (short && !fits(short) && budget > 2 && stillVisible()) {
      short = (await summarizeTaskForWidget(title, '', Math.max(2, Math.floor(budget * 0.7)))).trim()
    }
    if (!short || !fits(short) || short === title) return ''
    if (cache.size >= 256) cache.delete(cache.keys().next().value!)
    cache.set(key, short)
    return short
  }).finally(() => pending.delete(key))
  pending.set(key, {subscribers, result})
  queue = result.then(() => {}, () => {})
  return result
}

export function useFittedTitle(title: string, enabled: boolean, expanded: boolean) {
  const ref = useRef<HTMLSpanElement>(null)
  const [budget, setBudget] = useState(0)
  const fits = useRef<(text: string) => boolean>(() => false)
  const [short, setShort] = useState({key: '', text: ''})
  useEffect(() => {
    const node = ref.current
    if (!enabled || expanded || !node || typeof ResizeObserver === 'undefined') return
    const context = document.createElement('canvas').getContext('2d')
    if (!context) return
    let alive = true
    let visible = false
    const measure = () => {
      if (!alive) return
      const width = node.clientWidth
      const style = getComputedStyle(node)
      context.font = style.fontWeight + ' ' + style.fontSize + ' ' + style.fontFamily
      const unit = Math.max(1, context.measureText('任').width)
      const available = Math.floor(width / unit)
      fits.current = text => context.measureText(text).width <= width
      setBudget(visible && available > 0 && context.measureText(title).width > width
        ? Math.min(20, Math.max(1, Math.floor(available / 2) * 2)) : 0)
    }
    const resize = new ResizeObserver(measure)
    const viewport = new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; measure() })
    resize.observe(node)
    viewport.observe(node)
    void document.fonts.ready.then(measure)
    document.fonts.addEventListener('loadingdone', measure)
    return () => { alive = false; resize.disconnect(); viewport.disconnect(); document.fonts.removeEventListener('loadingdone', measure) }
  }, [title, enabled, expanded])
  const key = JSON.stringify([title,budget])
  useEffect(() => {
    if (!enabled || expanded || !budget || cache.has(key)) return
    let active = true
    const timer = window.setTimeout(() => {
      void requestTitle(title, budget, key, () => active, text => fits.current(text)).then(text => {
        if (active && text) setShort({key,text})
      }).catch(() => {})
    }, 300)
    return () => { active = false; window.clearTimeout(timer) }
  }, [title,budget,key,enabled,expanded])
  const candidate = cache.get(key) || (short.key === key && short.text)
  return {ref, text: enabled && !expanded && budget && candidate && fits.current(candidate) ? candidate : title}
}

import { posters } from './posters'
import { useEffect, useRef, useState } from 'react'
import { useTiming } from '../ui/Timing'
import type { Theme } from '../domain/workspace'
import { type Shutter, landscapePixelRatio, mix, clamp } from '@/views/public/home/geometry'
import { createValley } from '@/views/public/home/valley'
const shots: Record<Theme, Shutter> = {
  horizon: [0.34, 0.666, 0.046, 0],
  morning: [1.31, 1.31, 0, 1],
  dusk: [-0.31, 1.31, 0, 1],
  night: [-0.31, -0.31, 0, 1],
}

type Control = { theme: Theme; rate: number; reduce: boolean }
type Renderer = {
  resize: (width: number, height: number) => void
  frame: (elapsed: number, dt: number, x: number, y: number, settings: Control) => void
  dispose: () => void
}

async function landscape(canvas: HTMLCanvasElement, initial: Control): Promise<Renderer | undefined> {
  const model = await createValley(canvas)
  if (!model) return
  let current: Shutter = [...shots[initial.theme]]
  let start = current
  let last = initial.theme
  let progress = 1
  return {
    dispose: model.dispose,
    resize(width, height) {
      const dpr = Math.min(landscapePixelRatio(width, height, devicePixelRatio), 2)
      canvas.width = Math.round(width * dpr)
      canvas.height = Math.round(height * dpr)
    },
    frame(elapsed, dt, x, y, options) {
      const { theme, rate, reduce } = options
      if (last !== theme) {
        start = current
        last = theme
        progress = 0
      }
      progress = reduce ? 1 : clamp(progress + dt / (0.72 * rate))
      const k = progress * progress * (3 - 2 * progress)
      current = start.map((from, i) => mix(from, shots[theme][i], k)) as Shutter
      model.draw({
        shutter: current,
        hover: [0, 0, 0],
        sunset: 0,
        night: 0,
        x,
        y,
        time: elapsed,
        reduced: reduce,
      })
    },
  }
}

// Work only while visible. Using a separate canvas cleanup prevents a late
// async decode from keeping an obsolete renderer alive in Strict Mode.
export function Sky({ theme }: { theme: Theme }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const { rate, reduce } = useTiming()
  const settings = useRef({ theme, rate, reduce })
  const [mode, setMode] = useState<'poster' | 'gpu' | 'fallback'>('poster')
  const [generation, setGeneration] = useState(0)

  useEffect(() => {
    settings.current = { theme, rate, reduce }
  }, [theme, rate, reduce])
  useEffect(() => {
    const node = canvas.current
    if (!node || reduce) {
      setMode('poster')
      return
    }
    let dead = false
    let active = false
    let renderer: Renderer | undefined
    let cursorX = 0,
      cursorY = 0,
      x = 0,
      y = 0
    let frameId = 0,
      clock = 0,
      previous = 0
    const head = node.closest('header') ?? node
    function tick(now: number) {
      if (dead || !renderer || !active || document.hidden) return
      frameId = requestAnimationFrame(tick)
      const drift = Math.abs(cursorX - x) + Math.abs(cursorY - y)
      if (previous && now - previous < (drift > 0.015 ? 14 : 31)) return
      const dt = Math.min((now - (previous || now)) / 1000, 0.065)
      previous = now
      const ease = 1 - Math.exp(-dt * 5)
      x += (cursorX - x) * ease
      y += (cursorY - y) * ease
      renderer.frame(clock, dt, x, y, settings.current)
      clock += dt
    }
    function update() {
      cancelAnimationFrame(frameId)
      previous = 0
      if (active && !document.hidden && !dead && renderer) frameId = requestAnimationFrame(tick)
    }
    function measure() {
      if (renderer && node && node.clientWidth && node.clientHeight)
        renderer.resize(node.clientWidth, node.clientHeight)
    }
    function move(e: PointerEvent) {
      if (e.pointerType === 'touch') return
      const rect = head.getBoundingClientRect()
      cursorX = (2 * (e.clientX - rect.left)) / rect.width - 1
      cursorY = (2 * (e.clientY - rect.top)) / rect.height - 1
    }
    function leave() {
      cursorX = 0
      cursorY = 0
    }
    function lost(event: Event) {
      event.preventDefault()
      cancelAnimationFrame(frameId)
      renderer?.dispose()
      renderer = undefined
      setMode('fallback')
    }
    function restored() {
      setGeneration(value => value + 1)
    }
    const resize = new ResizeObserver(measure)
    const visible = new IntersectionObserver(([entry]) => {
      active = entry.isIntersecting
      update()
    })
    const target = head as HTMLElement
    resize.observe(node)
    visible.observe(node)
    target.addEventListener('pointermove', move)
    target.addEventListener('pointerleave', leave)
    document.addEventListener('visibilitychange', update)
    node.addEventListener('webglcontextlost', lost)
    node.addEventListener('webglcontextrestored', restored)

    queueMicrotask(async () => {
      if (dead) return
      try {
        const ready = await landscape(node, settings.current)
        if (dead) {
          ready?.dispose()
          return
        }
        if (!ready) {
          setMode('fallback')
          return
        }
        renderer = ready
        measure()
        renderer.frame(0, 0, 0, 0, settings.current)
        setMode('gpu')
        update()
      } catch {
        if (!dead) setMode('fallback')
      }
    })
    return () => {
      dead = true
      resize.disconnect()
      visible.disconnect()
      target.removeEventListener('pointermove', move)
      target.removeEventListener('pointerleave', leave)
      node.removeEventListener('webglcontextlost', lost)
      node.removeEventListener('webglcontextrestored', restored)
      document.removeEventListener('visibilitychange', update)
      cancelAnimationFrame(frameId)
      renderer?.dispose()
    }
  }, [reduce, generation])
  const live = !reduce && mode === 'gpu'
  return (
    <div className="ambient sky" data-mode={reduce ? 'still' : mode} aria-hidden="true">
      <img className="landscape-poster" src={posters[theme]} alt="" />
      <canvas ref={canvas} style={{ opacity: live ? 1 : 0 }} />
    </div>
  )
}

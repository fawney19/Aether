import { computed, onMounted, onUnmounted, ref, watch, type Ref } from 'vue'
import { useDevicePixelRatio, useEventListener, usePreferredReducedMotion, useResizeObserver } from '@vueuse/core'
import {
  chapterAt, clamp, ease, getShutter, labelBounds, landscapePixelRatio, markLoopSeconds, mix, openingLabels,
  skyLoopSeconds, sliceClip, stops, storyAt, type Chapter, type Weights,
} from './geometry'
import { createValley, type Valley } from './valley'
import { log } from '@/utils/logger'

export type { Chapter } from './geometry'

export function usePanorama(
  viewport: Ref<HTMLElement | null>,
  stage: Ref<HTMLElement | null>,
  canvas: Ref<HTMLCanvasElement | null>,
  active: Ref<number>,
  title?: Ref<{ draw: (time: number, x: number, y: number) => void } | null>,
) {
  const chapter = ref<Chapter>(0)
  const expanded = ref(false)
  const showGuide = ref(false)
  const hovered = ref(-1)
  const ready = ref<boolean>()
  const reduced = usePreferredReducedMotion()
  const markMode = computed(() => {
    if (reduced.value === 'reduce' || ready.value === undefined) return 'still'
    return ready.value ? 'live' : 'fallback'
  })
  const { pixelRatio } = useDevicePixelRatio()
  const hover: Weights = [0, 0, 0]
  const weights: Weights = [0, 0, 0]
  let from: Weights = [...weights]
  let valley: Valley | undefined
  let request = 0
  let lastTime = 0
  let elapsed = 0
  let markElapsed = 0
  let phase = 1
  let width = 0
  let height = 0
  let progress = 0
  let reading = 0
  let target = 0
  let x = 0
  let y = 0
  let targetX = 0
  let targetY = 0
  let scrollAt = -Infinity
  let dirty = true
  let destroyed = false

  function schedule() {
    if (!request && !destroyed && !document.hidden) request = requestAnimationFrame(tick)
  }

  function cancel() {
    cancelAnimationFrame(request)
    request = lastTime = 0
  }

  function updateStage(moving = true) {
    const el = stage.value
    if (!el) return
    const narrow = width < 560
    const { chapter: current, exit, arrive, leave, reveal, sunset, night } = storyAt(progress, reading)
    chapter.value = current
    const shutter = getShutter(exit, narrow, elapsed, x, hover, weights)
    valley?.draw({ shutter, hover, sunset, night, x, y, time: elapsed, reduced: reduced.value === 'reduce' })
    if (exit < 1 && shutter[3] < 0.29 && reduced.value !== 'reduce') title?.value?.draw(markElapsed, x, y)
    // The idle sky keeps moving while the text and controls remain still.
    if (!moving && (expanded.value || current !== 0)) return
    const whole = shutter[3]
    showGuide.value = whole > 0.32
    const style = el.style
    const entry = 1 - exit
    style.setProperty('--entry', String(entry))
    style.setProperty('--intro', String(entry * (1 - ease(whole, 0, 0.29))))
    style.setProperty('--guide', String(entry * ease(whole, 0.32, 0.94)))
    style.setProperty('--sky-opacity', String(entry * (1 - ease(whole, 0.08, 0.36))))
    style.setProperty('--veil', String(whole * 0.22))
    style.setProperty('--arrive', String(arrive))
    style.setProperty('--leave', String(leave))
    style.setProperty('--reveal', String(reveal))
    style.setProperty('--sunset', String(sunset))
    style.setProperty('--night', String(night))
    if (exit === 1) return
    const { y: rowY, spread } = openingLabels(width, height)
    const labelY = mix(rowY, narrow ? 0.746 : 0.763, whole) - (reduced.value === 'reduce' ? 0 : 0.06 * exit)
    style.setProperty('--label-y', `${labelY * 100}%`)
    for (let i = 0; i < 3; i++) {
      const bounds = labelBounds(shutter, i, labelY)
      // Only an expanding panorama can resize the wordmark.
      const size = whole * ease(bounds.width, 0.38, 0.972)
      const clip = sliceClip(shutter, i)
      style.setProperty(`--clip-${i}`, clip)
      // Keep the brand row centred on the title, even as the dividers move.
      const column = 0.5 + (i - 1) * spread
      const center = mix(column, bounds.center, ease(whole, 0, 0.25))
      style.setProperty(`--center-${i}`, `${center * 100}%`)
      style.setProperty(`--scale-${i}`, String(1 + 0.31 * size))
      style.setProperty(`--visible-${i}`, String(ease(bounds.width, 0.189, 0.267)))
    }
  }

  function tick(now: number) {
    request = 0
    if (!width || !height || document.hidden) return
    const still = reduced.value === 'reduce'
    const delta = lastTime ? Math.min((now - lastTime) / 1000, 0.09) : 0.017
    const destination = chapterAt(target)
    const lit = !expanded.value && destination === 0 ? hovered.value : -1
    const moving = dirty || phase < 1 || reading !== destination || target !== progress || x !== targetX || y !== targetY ||
      hover.some((value, i) => value !== Number(lit === i))
    // The initial delta is synthetic. Throttling it would prevent an idle
    // page from starting the clock after the textures finish loading.
    const idleView = expanded.value || chapter.value !== 0
    const interval = idleView ? 1 / 15 : 1 / 30
    if (!moving && !still && lastTime && delta < interval - 0.0005) {
      // Let the small mark use the display refresh rate between sky frames.
      // Sample the in-between time without advancing the panorama twice.
      if (!idleView && valley) title?.value?.draw((markElapsed + delta) % markLoopSeconds, x, y)
      schedule()
      return
    }
    lastTime = now
    if (!still && valley) {
      elapsed = (elapsed + delta * (idleView ? 0.42 : 1)) % skyLoopSeconds
      if (!idleView) markElapsed = (markElapsed + delta) % markLoopSeconds
    }
    dirty = false
    const smooth = (a: number, b: number, speed: number) =>
      still || Math.abs(a - b) < 0.0001 ? b : mix(b, a, Math.exp(-speed * delta))
    x = still ? 0 : smooth(x, targetX, 7.5)
    y = still ? 0 : smooth(y, targetY, 7.5)
    progress = smooth(progress, target, 20)
    const step = delta / 0.54
    reading = still ? destination : Math.max(reading - step, Math.min(reading + step, destination))
    phase = still ? 1 : clamp(phase + delta / 0.89)
    for (const i of [0, 1, 2] as const) {
      hover[i] = smooth(hover[i], Number(lit === i), 10)
      weights[i] = mix(from[i], Number(expanded.value && active.value === i), ease(phase, 0, 1))
    }
    updateStage(moving)
    if (!still && (valley || moving)) schedule()
    else lastTime = 0
  }

  function scroll() {
    const el = viewport.value
    if (!el) return
    target = clamp(el.scrollTop / Math.max(1, el.scrollHeight - el.clientHeight))
    hovered.value = -1
    scrollAt = performance.now()
    dirty = true
    schedule()
  }

  function go(index: Chapter) {
    const el = viewport.value
    if (!el) return
    el.scrollTo({
      top: stops[index] * (el.scrollHeight - el.clientHeight),
      behavior: reduced.value === 'reduce' ? 'auto' : 'smooth',
    })
  }

  function resize() {
    const el = stage.value
    const surface = canvas.value
    if (!el || !surface) return
    const heightChanged = height > 0 && height !== el.clientHeight
    if (width !== el.clientWidth || heightChanged) {
      // ResizeObserver can run after a pointer event in the new viewport.
      // Discard offsets that were normalised against the previous dimensions.
      x = y = targetX = targetY = 0
    }
    width = el.clientWidth
    height = el.clientHeight
    if (!width || !height) return
    if (heightChanged && viewport.value) {
      // Keep the same chapter when the address bar collapses or a phone rotates.
      const view = viewport.value
      view.scrollTop = target * (view.scrollHeight - view.clientHeight)
    }
    const ratio = landscapePixelRatio(width, height, pixelRatio.value)
    const bufferWidth = Math.round(width * ratio)
    const bufferHeight = Math.round(height * ratio)
    if (surface.width !== bufferWidth) surface.width = bufferWidth
    if (surface.height !== bufferHeight) surface.height = bufferHeight
    scroll()
    progress = target
    reading = chapterAt(target)
    updateStage()
  }

  function onPointer(event: PointerEvent) {
    if (event.pointerType === 'touch' || reduced.value === 'reduce' || !width || !height) return
    targetX = 1 - 2 * clamp(event.clientX / width)
    targetY = 1 - 2 * clamp(event.clientY / height)
    schedule()
  }

  function leave() {
    hovered.value = -1
    targetX = targetY = 0
    schedule()
  }

  function canPreview(event: PointerEvent) {
    return event.pointerType === 'mouse' && performance.now() - scrollAt > 180
  }

  async function load() {
    if (!canvas.value) return
    try {
      const next = await createValley(canvas.value)
      if (destroyed) {
        next?.dispose()
        return
      }
      valley = next
      updateStage()
      ready.value = Boolean(valley)
      schedule()
    } catch (error) {
      ready.value = false
      log.warn('Using the static landscape', error)
    }
  }

  watch([active, expanded], () => {
    from = [...weights]
    phase = 0
    hovered.value = -1
    schedule()
  })
  watch([reduced, hovered], () => { dirty = true; schedule() })
  useEventListener(document, 'visibilitychange', () => document.hidden ? cancel() : schedule())
  useEventListener(canvas, 'webglcontextlost', (event) => {
    event.preventDefault()
    ready.value = false
    valley = undefined
  })
  useEventListener(canvas, 'webglcontextrestored', load)
  useEventListener(viewport, 'scroll', scroll, { passive: true })
  useEventListener(stage, 'pointermove', onPointer, { passive: true })
  useEventListener(stage, 'pointerleave', leave)
  useResizeObserver(stage, resize)
  watch(pixelRatio, resize)
  onMounted(() => {
    resize()
    if (reduced.value !== 'reduce') void load()
  })
  watch(reduced, value => {
    if (value !== 'reduce' && !valley) void load()
  })
  onUnmounted(() => {
    destroyed = true
    cancel()
    valley?.dispose()
  })

  return { ready, markMode, expanded, showGuide, hovered, chapter, go, canPreview }
}

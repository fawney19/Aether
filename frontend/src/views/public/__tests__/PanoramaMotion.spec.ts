import { createApp, h, nextTick, ref } from 'vue'
import { expect, it, vi } from 'vitest'
import { getShutter, skyLoopSeconds } from '../home/geometry'
import { usePanorama } from '../home/usePanorama'
import { createValley, type Valley } from '../home/valley'

vi.mock('../home/valley', () => ({ createValley: vi.fn() }))

it('starts the sky clock when textures finish loading without waiting for a pointer event', async () => {
  let load!: (renderer: Valley) => void
  vi.mocked(createValley).mockReturnValueOnce(new Promise(resolve => { load = resolve }))
  const draw = vi.fn<Valley['draw']>()
  const dispose = vi.fn()
  let frame: FrameRequestCallback
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    frame = callback
    return 1
  })
  const stage = document.createElement('div')
  Object.defineProperties(stage, { clientWidth: { value: 1440 }, clientHeight: { value: 900 } })
  const app = createApp({
    setup() {
      usePanorama(ref(stage), ref(stage), ref(document.createElement('canvas')), ref(1))
      return () => h('div')
    },
  })
  try {
    app.mount(document.createElement('div'))
    // Let the initial resize settle before the WebGL renderer becomes available.
    frame!(10)
    frame!(60)
    load({ draw, dispose })
    await Promise.resolve()
    frame!(250)
    frame!(300)
    expect(draw.mock.lastCall?.[0].time).toBeGreaterThan(0)
  } finally {
    app.unmount()
    vi.unstubAllGlobals()
  }
  expect(dispose).toHaveBeenCalledOnce()
})

it('keeps the three hit areas continuous across the end of a sky cycle', () => {
  const cuts = (time: number) => getShutter(0, false, time, 0, [0, 0, 0], [0, 0, 0])
  cuts(0).forEach((edge, i) => expect(cuts(skyLoopSeconds)[i]).toBeCloseTo(edge, 9))
})

it('keeps the light tied to scroll distance and leaves one readable chapter after a short gesture', async () => {
  const draw = vi.fn<Valley['draw']>()
  vi.mocked(createValley).mockResolvedValueOnce({ draw, dispose: vi.fn() })
  let frame: FrameRequestCallback
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    frame = callback
    return 1
  })
  const stage = document.createElement('div')
  Object.defineProperties(stage, {
    clientWidth: { value: 1440 }, clientHeight: { value: 900 }, scrollHeight: { value: 2880 },
  })
  let panorama: ReturnType<typeof usePanorama>
  const app = createApp({
    setup() {
      panorama = usePanorama(ref(stage), ref(stage), ref(document.createElement('canvas')), ref(1))
      return () => h('div')
    },
  })
  let time = 0
  const advance = (frames: number) => {
    for (let i = 0; i < frames; i++) frame(time += 20)
  }
  const scroll = (top: number) => {
    stage.scrollTop = top
    stage.dispatchEvent(new Event('scroll'))
  }
  const light = () => draw.mock.lastCall![0]
  const value = (name: string) => Number(stage.style.getPropertyValue(name))

  try {
    app.mount(document.createElement('div'))
    await nextTick()
    advance(5)
    expect(light()).toMatchObject({ sunset: 0, night: 0 })
    scroll(230)
    advance(7)
    const start = light().sunset
    expect(start).toBeGreaterThan(0)
    advance(32)
    const partial = light().sunset
    expect(partial).toBeGreaterThan(start)
    expect(partial).toBeLessThan(1)
    expect(panorama!.chapter.value).toBe(1)
    expect(value('--intro')).toBe(0)
    expect(value('--arrive')).toBe(1)
    expect(value('--leave')).toBe(0)
    scroll(812)
    advance(40)
    expect(light().sunset).toBeCloseTo(1)
    expect(light().night).toBe(0)

    scroll(1260)
    advance(40)
    expect(panorama!.chapter.value).toBe(2)
    expect(value('--leave')).toBe(1)
    expect(value('--reveal')).toBe(1)
    expect(light().night).toBeGreaterThan(0)
    expect(light().night).toBeLessThan(1)
    scroll(1980)
    advance(40)
    expect(light().night).toBe(1)

    scroll(230)
    advance(40)
    expect(light().sunset).toBeCloseTo(partial)
    expect(light().night).toBe(0)
    scroll(0)
    advance(40)
    expect(panorama!.chapter.value).toBe(0)
    expect(light()).toMatchObject({ sunset: 0, night: 0 })
    expect(value('--intro')).toBe(1)
    expect(value('--arrive')).toBe(0)
  } finally {
    app.unmount()
    vi.unstubAllGlobals()
  }
})

it('draws intermediate logo frames without doubling the sky clock or the landscape workload', async () => {
  const sky = vi.fn<Valley['draw']>()
  const logo = vi.fn()
  vi.mocked(createValley).mockResolvedValueOnce({ draw: sky, dispose: vi.fn() })
  let frame: FrameRequestCallback
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    frame = callback
    return 1
  })
  const stage = document.createElement('div')
  Object.defineProperties(stage, { clientWidth: { value: 1440 }, clientHeight: { value: 900 } })
  const app = createApp({
    setup() {
      usePanorama(ref(stage), ref(stage), ref(document.createElement('canvas')), ref(1), ref({ draw: logo }))
      return () => h('div')
    },
  })
  try {
    app.mount(document.createElement('div'))
    await nextTick()
    frame!(100)
    const initial = logo.mock.lastCall![0]
    sky.mockClear()
    logo.mockClear()
    frame!(117)
    expect(sky).not.toHaveBeenCalled()
    expect(logo.mock.lastCall![0]).toBeCloseTo(initial + 0.017, 6)
    frame!(134)
    expect(sky).toHaveBeenCalledOnce()
    expect(logo).toHaveBeenCalledTimes(2)
    expect(logo.mock.lastCall![0]).toBeCloseTo(initial + 0.034, 6)
    expect(sky.mock.lastCall![0].time).toBeCloseTo(initial + 0.034, 6)
  } finally {
    app.unmount()
    vi.unstubAllGlobals()
  }
})

import { redrawCharts } from '../skins/charts'
import { readPalette } from '../skins/palette'
import { applySkin, resolveSkin } from '../skins/registry'
import {
  createContext,
  useContext,
  useLayoutEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import { MotionConfig } from 'motion/react'
import { pace, type Preferences } from '../domain/workspace'

import { defaultCurve } from '../skins/types'
export const timing = { press: 150, select: 200, panel: 300, scene: 500 }
const PaletteContext = createContext<ReturnType<typeof readPalette> | null>(null)
export const usePalette = () => useContext(PaletteContext) ?? readPalette()
const MotionContext = createContext({ reduce: false, system: false, rate: 1, ease: defaultCurve })
export const useTiming = () => useContext(MotionContext)

export function useMedia(query: string) {
  const matcher = useMemo(() => window.matchMedia(query), [query])
  return useSyncExternalStore(
    notify => {
      matcher.addEventListener('change', notify)
      return () => matcher.removeEventListener('change', notify)
    },
    () => matcher.matches,
  )
}
export function Timing({ options, children }: { options: Preferences; children: ReactNode }) {
  const system = useMedia('(prefers-reduced-motion: reduce)')
  const dark = useMedia('(prefers-color-scheme: dark)')
  const tone = options.mode === 'system' ? (dark ? 'dark' : 'light') : options.mode
  const reduce = system || options.reduced
  const [palette, setPalette] = useState(readPalette)
  const skin = resolveSkin(options.skin)
  const ease = skin.curve ?? defaultCurve
  const rate = reduce ? 0 : pace[options.tempo] * (skin.timeScale ?? 1)
  const value = useMemo(() => ({ reduce, system, rate, ease }), [reduce, system, rate, ease])
  useLayoutEffect(() => {
    const element = document.documentElement
    element.dataset.tempo = options.tempo
    element.dataset.reduced = String(reduce)
    element.dataset.reduceMotion = String(reduce)
    applySkin(options, tone)
    setPalette(readPalette())
    redrawCharts()
    for (const [token, ms] of Object.entries(timing)) {
      element.style.setProperty('--t-' + token, Math.max(1, Math.round(ms * rate)) + 'ms')
    }
    document
      .querySelector('meta[name="theme-color"]')
      ?.setAttribute('content', getComputedStyle(element).getPropertyValue('--canvas').trim())
  }, [options, reduce, rate, tone])
  return (
    <MotionContext.Provider value={value}>
      <PaletteContext.Provider value={palette}>
        <MotionConfig
          reducedMotion={reduce ? 'always' : 'user'}
          transition={{ duration: (timing.select * rate) / 1000, ease }}
        >
          {children}
        </MotionConfig>
      </PaletteContext.Provider>
    </MotionContext.Provider>
  )
}

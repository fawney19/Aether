import { defaultSkin, type Theme } from '../domain/workspace.ts'

export type Mode = 'light' | 'dark' | 'system'
export type Tone = Exclude<Mode, 'system'>
export type Density = 'comfortable' | 'compact'
export type Header = 'panorama' | 'rule' | 'flat'
export type Curve = readonly [number, number, number, number]
export const defaultCurve: Curve = [0.22, 0.68, 0.24, 1]
type Semantic =
  | 'canvas'
  | 'surface'
  | 'field'
  | 'float'
  | 'soft'
  | 'hover'
  | 'selected'
  | 'ink'
  | 'sub'
  | 'quiet'
  | 'line'
  | 'stroke'
  | 'thumb-off'
  | 'action'
  | 'on-action'
  | 'active'
  | 'knob'
  | 'openai'
  | 'claude'
  | 'gemini'
  | 'chart-1'
  | 'chart-2'
  | 'chart-3'
  | 'chart-4'
  | 'ok'
  | 'warn'
  | 'error'
  | 'veil'
  | 'shadow'
  | 'rail'
  | 'nav-active'
  | 'nav-text'
  | 'panel-shadow'
  | 'action-shadow'
  | 'accent-tint'
type Shape =
  | 'r-panel'
  | 'r-control'
  | 'nav-radius'
  | 'font-body'
  | 'font-title'
  | 'font-metric'
  | 'row-height'
  | 'nav-height'
  | 'pad'
  | 'section-gap'
  | 'ease-out'
  | 'ease-in'
  | 'control-height'
  | 'panel-border'
  | 'marker-size'
  | 'r-badge'
  | 'control-weight'
export type Tokens = Partial<Record<Semantic | Shape, string>>
export interface Skin {
  id: string
  title: string
  subtitle: string
  order: number
  sample: [string, string, string]
  header: Header
  /** Integrate the daily summary with the landscape and pair trends with their context. */
  dashboard?: 'landscape'
  preview?: 'palette' | 'scene'
  /** Shape and layout defaults independent of appearance mode. */
  common?: Tokens
  light?: Tokens
  dark?: Tokens
  /** Active navigation marker and motion are presentation choices shared across all pages. */
  marker?: 'dot' | 'line' | 'none'
  timeScale?: number
  curve?: Curve
}
export interface Appearance {
  skin: string
  mode: Mode
  density: Density
  theme: Theme
}
export function paletteKey(scene: Theme, tone: Tone): Theme {
  if (tone === 'dark') return scene === 'night' ? 'night' : 'horizon'
  return scene === 'dusk' ? 'dusk' : 'morning'
}
export function skinStyles(skin: Skin, tone: Tone, density: Density) {
  const all: Tokens = {
    ...skin.common,
    ...skin[tone],
    ...(density === 'compact'
      ? { 'row-height': '42px', 'nav-height': '32px', pad: '14px', 'section-gap': '14px' }
      : {}),
  }
  return {
    '--ease': 'cubic-bezier(' + (skin.curve ?? defaultCurve).join(',') + ')',
    ...Object.fromEntries(
      Object.entries(all)
        .filter(([, val]) => val != null)
        .map(([key, val]) => ['--' + key, val]),
    ),
  }
}

export function catalog(list: Skin[]) {
  if (!list.length) throw new Error('At least one skin is required')
  const keys = new Set<string>()
  for (const skin of list) {
    if (!skin || !/^[a-z][a-z0-9-]*$/.test(skin.id) || !skin.title?.trim())
      throw new Error('Invalid skin id or title')
    if (keys.has(skin.id)) throw new Error('Duplicate skin id ' + skin.id)
    if (!Number.isFinite(skin.order) || !Number.isFinite(skin.timeScale ?? 1) || (skin.timeScale ?? 1) <= 0)
      throw new Error('Invalid skin order or speed for ' + skin.id)
    keys.add(skin.id)
  }
  const skins = [...list].sort((a, b) => a.order - b.order || a.id.localeCompare(b.id))
  const fallback = skins.find(x => x.id === defaultSkin) ?? skins[0]
  return { skins, resolveSkin: (id: string) => skins.find(x => x.id === id) ?? fallback }
}

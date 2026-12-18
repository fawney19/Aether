import type { Appearance } from '../skins/types.ts'
export type Theme = 'horizon' | 'morning' | 'dusk' | 'night'
export const themes = [
  { id: 'horizon', name: '全景' },
  { id: 'morning', name: '晨光' },
  { id: 'dusk', name: '暮色' },
  { id: 'night', name: '星夜' },
] as const
export const tempos = { calm: '舒缓', normal: '标准', quick: '轻快' }
export type Tempo = keyof typeof tempos
export const pace = { calm: 1.5, normal: 1, quick: 0.72 }
export const layouts = [
  { id: 'side', zh: '侧栏', en: 'Sidebar' },
  { id: 'split', zh: '双栏', en: 'Split' },
  { id: 'top', zh: '顶部', en: 'Top' },
  { id: 'dock', zh: '悬浮', en: 'Dock' },
] as const
export type Layout = (typeof layouts)[number]['id']
export interface Preferences extends Appearance {
  layout: Layout
  theme: Theme
  tempo: Tempo
  reduced: boolean
}
export const defaultSkin = 'mono'
export const defaults: Preferences = {
  theme: 'horizon',
  tempo: 'normal',
  reduced: false,
  layout: 'side',
  skin: defaultSkin,
  mode: 'dark',
  density: 'comfortable',
}

export const preferenceKey = 'aether.react.study.v1'
export function restoreSettings(): Preferences {
  try {
    const p = JSON.parse(localStorage.getItem(preferenceKey) || '{}')
    return {
      layout: layouts.find(l => l.id === p?.layout)?.id ?? defaults.layout,
      skin: typeof p?.skin === 'string' ? p.skin : defaults.skin,
      mode: ['dark', 'light', 'system'].includes(p?.mode) ? p.mode : defaults.mode,
      density: p?.density === 'compact' ? 'compact' : 'comfortable',
      theme: themes.some(t => t.id === p?.theme) ? p.theme : defaults.theme,
      tempo: Object.hasOwn(tempos, p?.tempo) ? p.tempo : defaults.tempo,
      reduced: p?.reduced === true,
    }
  } catch {
    return defaults
  }
}
export function saveSettings(p: Preferences) {
  try {
    localStorage.setItem(preferenceKey, JSON.stringify(p))
  } catch {
    /* file: or private mode */
  }
}

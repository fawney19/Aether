import { catalog, paletteKey, skinStyles, type Skin, type Appearance, type Tone } from './types'

// One file per skin. Discovery, picker, defaults and fallbacks share this list.
const files = import.meta.glob<Skin>('./catalog/*.ts', { eager: true, import: 'default' })
// Optional CSS is inserted only for the selected skin. No global bundle of overrides.
const styles = import.meta.glob<string>('./catalog/*.css', {
  query: '?inline',
  eager: true,
  import: 'default',
})
export const { skins, resolveSkin } = catalog(Object.values(files))

export function applySkin(p: Appearance, tone: Tone) {
  const root = document.documentElement
  const skin = resolveSkin(p.skin)
  root.dataset.theme = paletteKey(skin.header === 'panorama' ? p.theme : 'horizon', tone)
  root.dataset.skin = skin.id
  root.dataset.tone = tone
  root.dataset.density = p.density
  root.dataset.header = skin.header
  root.dataset.marker = skin.marker ?? 'dot'
  // Atomically replace overrides so a sparse skin cannot inherit the previous one.
  let target = document.getElementById('aether-skin')
  if (!target) {
    target = document.createElement('style')
    target.id = 'aether-skin'
    document.head.appendChild(target)
  }
  const vars = skinStyles(skin, tone, p.density)
  target.textContent =
    'html:root[data-skin][data-tone]{' +
    Object.entries(vars)
      .map(([k, v]) => k + ':' + v)
      .join(';') +
    '}' +
    (styles['./catalog/' + skin.id + '.css'] ?? '')
  // Existing heatmaps interpolate alpha via rgba(var(--color-primary-rgb), opacity).
  const accent = getComputedStyle(root).getPropertyValue('--active').trim()
  const hex = /^#([\da-f]{6})$/i.exec(accent)?.[1]
  if (hex) {
    const rgb = [0, 2, 4].map(offset => parseInt(hex.slice(offset, offset + 2), 16))
    target.textContent += 'html[data-console] body{--color-primary-rgb:' + rgb.join(',') + '}'
  }
  return skin
}

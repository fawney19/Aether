// Canvas does not inherit custom properties. Resolve them where the active skin is applied.
const series = ['chart-1', 'chart-2', 'chart-3', 'chart-4', 'warn']
export function readPalette() {
  const style = getComputedStyle(document.documentElement)
  const get = (key: string) => style.getPropertyValue('--' + key).trim()
  const colors = series.map(get)
  return {
    text: get('quiet'),
    line: get('line'),
    ink: get('ink'),
    panel: get('float'),
    series: colors,
    fills: colors.map(color => 'color-mix(in srgb, ' + color + ' 8%, transparent)'),
    font: get('font-body'),
    radius: parseFloat(get('r-control')) || 0,
  }
}

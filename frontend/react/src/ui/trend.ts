export type DailyPoint = {
  label: string
  requests: number
  response: number | null
  tokens: number | null
  failed?: number | null
  cost?: number | null
}
export type Dimension = 'requests' | 'tokens' | 'response' | 'failed' | 'cost'

export function chartLimit(high: number, dimension: Dimension) {
  const scale = Math.pow(10, Math.floor(Math.log10(high || 1)))
  return Math.max(dimension === 'cost' && high > 0 ? scale : 1, (Math.ceil((high / scale) * 2) * scale) / 2)
}

export function chartSeries(series: DailyPoint[], dimension: Dimension) {
  const values = series
    .map(row => row[dimension])
    .map(n => (n != null && Number.isFinite(n) && n >= 0 ? n : null))
  const high = values.reduce<number>((peak, n) => (n === null ? peak : Math.max(peak, n)), 0)
  const limit = chartLimit(high, dimension)
  const points = values.map((value, i) => ({
    value,
    x: (i / Math.max(1, series.length - 1)) * 1000,
    y: value == null ? null : 100 - (100 * value) / limit,
  }))
  // Missing observations split the shape. Joining them would imply a recorded value.
  const paths: { d: string; area: string; single: boolean; from: number; to: number }[] = []
  let start = 0
  for (let i = 0; i < points.length; i++) {
    const point = points[i]
    if (point.y == null) continue
    if (i === 0 || points[i - 1].y == null) {
      start = i
      paths.push({ d: 'M' + point.x + ' ' + point.y, area: '', single: true, from: i, to: i })
    } else {
      const part = paths[paths.length - 1]
      part.single = false
      part.to = i
      part.d += ' L' + point.x + ' ' + point.y
      part.area = part.d + ' V100 H' + points[start].x + ' Z'
    }
  }
  return { limit, points, paths }
}

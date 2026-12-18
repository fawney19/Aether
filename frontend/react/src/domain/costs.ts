import type { ChartData } from 'chart.js'

function known(value: unknown) {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : null
}

export function costSeries(data: ChartData<'bar'>) {
  const columns = (data.labels ?? []).map((label, index) => {
    const values = data.datasets.map(row => known(row.data[index]))
    const total = values.reduce<number | null>(
      (sum, value) => (value === null ? sum : (sum ?? 0) + value),
      null,
    )
    return { date: String(label), values, total }
  })
  const peak = columns.reduce((high, c) => Math.max(high, c.total ?? 0), 0)
  return { columns, peak }
}

export function costParts(data: ChartData<'doughnut'> | null) {
  if (!data) return []
  const rows = (data.labels ?? [])
    .map((label, i) => ({ name: String(label), amount: known(data.datasets[0]?.data[i]) ?? 0 }))
    .filter(row => row.amount > 0)
  const total = rows.reduce((sum, row) => sum + row.amount, 0)
  return rows.map(row => ({ ...row, fraction: row.amount / total }))
}

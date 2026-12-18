import { test } from 'node:test'
import assert from 'node:assert/strict'
import { costSeries, costParts } from '../src/domain/costs.ts'
import { chartLimit } from '../src/ui/trend.ts'
import mono from '../src/skins/catalog/mono.ts'
import skyline from '../src/skins/catalog/skyline.ts'

test('daily costs distinguish a free day, unknown data and a partial subtotal', () => {
  const { columns, peak } = costSeries({
    labels: ['A', 'B', 'C', 'D'],
    datasets: [{ data: [3.25, 0, 1.5, null] }, { data: [1.25, 0, null, NaN] }, { data: [0, 0, -1] }],
  })
  assert.deepEqual(
    columns.map(c => c.total),
    [4.5, 0, 1.5, null],
  )
  assert.deepEqual(columns[2].values, [1.5, null, null])
  assert.equal(peak, 4.5)
  assert.deepEqual(costSeries({ datasets: [] }), { columns: [], peak: 0 })
})
test('provider shares use the known subtotal and omit unconfirmed amounts', () => {
  const data = costParts({
    labels: ['North', 'South', 'West', 'East', 'Free'],
    datasets: [{ data: [0.75, 0.25, null, Infinity, 0] }],
  })
  assert.deepEqual(data, [
    { name: 'North', amount: 0.75, fraction: 0.75 },
    { name: 'South', amount: 0.25, fraction: 0.25 },
  ])
  assert.deepEqual(costParts(null), [])
  assert.deepEqual(costParts({ labels: ['Free'], datasets: [{ data: [0] }] }), [])
})
test('the daily trend and model cost bars use the same scale down to tiny costs', () => {
  assert.equal(chartLimit(172, 'cost'), 200)
  assert.equal(chartLimit(0.008, 'cost'), 0.008)
  assert.equal(chartLimit(0, 'cost'), 1)
})
test('landscape layout is opt-in and retains both theme palettes', () => {
  assert.equal(mono.dashboard, undefined)
  assert.equal(skyline.dashboard, 'landscape')
  for (const mode of ['light', 'dark']) {
    assert.notEqual(skyline[mode].ink, skyline[mode].surface)
    assert.notEqual(skyline[mode]['chart-1'], skyline[mode]['chart-2'])
  }
})

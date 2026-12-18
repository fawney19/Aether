import test from 'node:test'
import assert from 'node:assert/strict'
import { numberParts } from '../src/ui/numberParts.ts'
import { chartSeries } from '../src/ui/trend.ts'

test('changing magnitudes keeps the same units and decimal slots, with no fictional digits', () => {
  const digits = text => numberParts(text).filter(p => p.place !== null)
  const before = digits('$999.99')
  const after = digits('$1,000.00')
  assert.deepEqual(
    after.slice(1).map(d => d.id),
    before.map(d => d.id),
  )
  assert.deepEqual(
    after.map(d => d.place),
    [3, 2, 1, 0, -1, -2],
  )
  for (const text of [
    '$',
    '—',
    '1,024 / 68K',
    '1.4M / 277.2K',
    '99.0%',
    '0.0021s',
    '+3.5',
    '¥1,000,000.00',
  ]) {
    const parts = numberParts(text)
    assert.equal(parts.map(d => d.text).join(''), text)
    assert.equal(new Set(parts.map(p => p.id)).size, parts.length)
  }
})

const sample = values =>
  values.map((value, index) => ({ label: String(index), requests: index, tokens: 0, response: value }))

test('unknown or invalid latency leaves a gap and preserves the original time axis', () => {
  const { points, paths, limit } = chartSeries(sample([185, null, 32, 12, NaN, -1, 0]), 'response')
  assert.deepEqual(
    points.map(p => p.value),
    [185, null, 32, 12, null, null, 0],
  )
  assert.equal(limit, 200)
  assert.equal(points.at(-1).x, 1000)
  assert.equal(points.at(-1).y, 100)
  assert.deepEqual(
    paths.map(p => p.single),
    [true, false, true],
  )
  assert.deepEqual(
    paths.map(p => [p.from, p.to]),
    [
      [0, 0],
      [2, 3],
      [6, 6],
    ],
  )
  assert.match(paths[1].area, /Z$/)
  assert.equal(paths[0].area, '')
})

test('zero, absent and single-day series have distinct paths and finite positions', () => {
  assert.equal(chartSeries([], 'requests').points.length, 0)
  assert.equal(chartSeries(sample([null, null]), 'response').paths.length, 0)
  assert.deepEqual(chartSeries(sample([0]), 'tokens').points, [{ value: 0, x: 0, y: 100 }])
  assert.equal(chartSeries(sample([null, null]), 'tokens').paths[0].d, 'M0 100 L1000 100')
  assert.equal(chartSeries(sample([23, 45, 36]), 'requests').points[1].x, 500)
})

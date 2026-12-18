import assert from 'node:assert/strict'
import test from 'node:test'
import {
  billable,
  displayMoney,
  drillPath,
  failureFocus,
  orderRows,
  percentOf,
  personalBalances,
  personalPath,
  personalSummary,
  reportRows,
  reportView,
  rowPath,
  scopeName,
  success,
} from '../src/domain/report.ts'
import { chartSeries } from '../src/ui/trend.ts'
import { workspaceNavigation } from '../src/console/navigation.ts'

const range = { from: '2026-12-09T16:00:00Z', to: '2026-12-11T16:00:00Z', timezone: 'Asia/Shanghai' }
const part = '2026-12-10T16:00:00Z'
const money = (value, status = 'known', currency = 'USD') => ({ value, status, currency, basis: 'billable' })
function metric(id, done, failures, amount, cancelled = 0, active = 0) {
  const numerator = done - failures - cancelled
  return {
    id,
    label: id,
    request_count: done + active,
    failed_request_count: failures,
    cancelled_request_count: cancelled,
    success_rate: { numerator, denominator: done, value: done ? numerator / done : null },
    billable_amount: amount,
  }
}
const query = path => Object.fromEntries(new URL(path, 'https://example.test').searchParams)

test('money keeps unknown, known zero, fractions, estimates and partial subtotals distinct', () => {
  for (const raw of [
    null,
    undefined,
    money(''),
    money(null),
    money('  '),
    money('NaN'),
    money('4', 'unknown'),
  ]) {
    assert.equal(billable(raw).status, 'unknown')
    assert.equal(displayMoney(billable(raw), 'en-US'), '—')
  }
  assert.equal(displayMoney(billable(money('0')), 'en-US'), '$0.00')
  assert.equal(displayMoney(billable(money('0.000013')), 'en-US'), '$0.000013')
  assert.equal(billable(money('1.25', 'estimated')).status, 'estimated')
  assert.equal(billable(money('1.25', 'known_subtotal')).status, 'partial')
  assert.equal(billable(money('1.25', 'estimated_subtotal')).status, 'estimated-partial')
})

test('combine dates by model using completed counts, keeping cancellations and omitting in-flight requests from the denominator', () => {
  const rows = reportRows(
    {
      range,
      models: [
        metric('one', 1, 1, money('1.5')),
        metric('two', 0, 0, null, 0, 2),
        metric('one', 99, 0, money('0.25', 'estimated'), 1, 5),
      ],
    },
    'model',
  )
  assert.equal(rows.length, 2)
  assert.deepEqual(
    [rows[0].requests, rows[0].failed, rows[0].cancelled, rows[0].success, rows[0].terminal],
    [105, 1, 1, 98, 100],
  )
  assert.deepEqual(rows[0].amount, { status: 'estimated', value: 1.75, currency: 'USD' })
  assert.equal(success(metric('one', 100, 1, null, 1, 5)), 0.98)
  assert.equal(success(metric('two', 0, 0, null, 0, 2)), null)
})

test('a missing daily charge marks totals as partial, and incompatible currencies never sum', () => {
  const sum = amounts =>
    reportRows({ range, models: amounts.map(amt => metric('A', 1, 0, amt)) }, 'model')[0].amount
  assert.deepEqual(sum([null, money(3), null]), { status: 'partial', value: 3, currency: 'USD' })
  assert.equal(sum([money(0, 'known_subtotal'), money(0.11, 'estimated')]).status, 'estimated-partial')
  assert.equal(sum([null, null]).value, null)
  assert.equal(sum([money(2), money(3, 'known', 'CNY'), money(1)]).value, null)
})

test('rate formatting distinguishes zero, tiny error rates, and missing observations', () => {
  for (const invalid of [null, undefined, NaN, -1, 1.1]) assert.equal(percentOf(invalid, 'en-US'), '—')
  assert.deepEqual(
    [0, 0.000001, 0.1738, 0.999999, 1].map(rate => percentOf(rate, 'en-US')),
    ['0%', '<0.01%', '17.38%', '>99.99%', '100%'],
  )
})

test('unpriced and unfinished groups stay last in either direction, without mutating the input', () => {
  const rows = reportRows(
    {
      range,
      models: [
        metric('pending', 0, 0, null, 0, 52),
        metric('B', 100, 2, money(3)),
        metric('A', 2, 2, money(0)),
      ],
    },
    'model',
  )
  for (const key of ['amount', 'success']) {
    assert.deepEqual(
      orderRows(rows, key).map(r => r.name),
      ['B', 'A', null],
    )
    assert.deepEqual(
      orderRows(rows, key, 'ascending').map(r => r.name),
      ['A', 'B', null],
    )
  }
  assert.deepEqual(
    orderRows(rows, 'failed').map(r => r.requests),
    [100, 2, 52],
  )
  assert.equal(rows[0].requests, 52)
})

test('report links restore allowed dimensions and paging, with role-specific trend options', () => {
  const query = {
    group_by: 'date',
    order: 'asc',
    order_by: 'requests',
    metric: 'failed',
    report_page: '3',
    report_size: '20',
  }
  assert.deepEqual(reportView(query), {
    dimension: 'date',
    sort: 'requests',
    direction: 'ascending',
    field: 'failed',
    page: 3,
    pageSize: 20,
  })
  assert.equal(reportView({ group_by: 'date' }, true, true).sort, 'date')
  assert.equal(reportView(undefined, true, true).sort, 'failed')
  assert.equal(reportView(query, false).field, 'requests')
  assert.equal(reportView({ metric: 'cost' }, false).field, 'cost')
  assert.deepEqual(
    reportView({
      metric: 'cost',
      group_by: ['date'],
      order_by: 'date',
      report_page: '-1',
      report_size: '5000',
    }),
    reportView(),
  )
})

test('failure comparison is based on volume, scoped to one provider and suppressed for incomplete or tied groups', () => {
  const report = {
    range,
    summary: metric('period', 100, 10, null),
    coverage: { unrecoverable_bucket_count: 0 },
    providers: [{ ...metric('p1', 21, 7, null), label: 'First' }, metric('second', 79, 3, null)],
  }
  const focus = failureFocus(report)
  assert.deepEqual([focus.provider, focus.share, focus.failed, focus.totalFailed], ['First', 0.21, 7, 10])
  assert.deepEqual(query(focus.path), { ...range, status: 'failed', provider_id: 'p1' })
  assert.equal(failureFocus({ ...report, coverage: { unrecoverable_bucket_count: 1 } }), null)
  assert.equal(failureFocus({ ...report, summary: metric('period', 101, 10, null) }), null)
  assert.equal(failureFocus({ ...report, summary: metric('period', 100, 12, null) }), null)
  assert.equal(
    failureFocus({ ...report, providers: [metric('p1', 21, 5, null), metric('second', 79, 5, null)] }),
    null,
  )
  assert.equal(
    failureFocus({ ...report, providers: [metric('unknown', 21, 7, null), metric('second', 79, 3, null)] }),
    null,
  )
})

test('row links carry the exact calendar day, independent of which day has the most failures', () => {
  const days = [
    { ...metric('A', 10, 6, null), bucket_start: range.from, range: { ...range, to: part } },
    { ...metric('B', 10, 1, null), bucket_start: part, range: { ...range, from: part } },
  ]
  const newest = orderRows(reportRows({ days }, 'date'), 'date')[0]
  assert.deepEqual(query(rowPath(newest, true)), { ...range, from: part, status: 'failed' })
  assert.equal(scopeName(newest.range, 'en-US'), '12/11/2026 · Asia/Shanghai')
  assert.equal(scopeName(range, 'en-US'), '12/10/2026 – 12/11/2026 · Asia/Shanghai')
  assert.equal(rowPath({ ...newest, range: { ...range, from: range.to } }), null)
})

test('today snapshots with microseconds produce valid record boundaries', () => {
  const snapshot = { ...range, to: '2026-12-10T06:07:08.167832+00:00' }
  const link = query(drillPath('/admin/usage', snapshot, { is_stream: false }))
  assert.deepEqual(link, { ...range, to: '2026-12-10T06:07:09.000Z', is_stream: 'false' })
  assert.deepEqual(query(drillPath('/admin/cost-analysis', snapshot)), snapshot)
})

test('request drill-down scopes provider IDs, legacy names, models and explicit false flags', () => {
  const [p, legacy, missing] = reportRows(
    {
      range,
      providers: [
        { ...metric('id+7', 9, 3, null), label: 'Claude' },
        metric('旧版 & demo', 2, 0, null),
        metric(null, 1, 1, null),
      ],
    },
    'provider',
  )
  assert.deepEqual(query(rowPath(p, true)), { ...range, provider_id: 'id+7', status: 'failed' })
  assert.deepEqual(query(rowPath(legacy)), { ...range, provider: '旧版 & demo' })
  assert.equal(rowPath(missing), null)
  const [model, unknown] = reportRows(
    { range, models: [metric('vendor/model?a=3', 8, 0, null), metric(' Unknown ', 5, 1, null)] },
    'model',
  )
  assert.deepEqual(query(rowPath(model)), { ...range, model: 'vendor/model?a=3' })
  assert.equal(rowPath(unknown, true), null)
  assert.deepEqual(query(drillPath('/admin/usage', range, { is_stream: false, model: '' })), {
    ...range,
    is_stream: 'false',
  })
})

test('personal credit preserves account values, zeros and unlimited access without reading a translated title', () => {
  const credit = { currency: 'USD', unlimited: false, total_available_balance: 10.001, package_balance: 0, wallet_balance: 10.001 }
  const report = { stats: [{ name: 'old', value: '$77' }], credit }
  assert.deepEqual(personalBalances(report, 'en-US'), { balance: '$10.001', detail: 'Plan $0.00 · Wallet $10.001' })
  assert.equal(personalBalances({ ...report, credit: { ...credit, total_available_balance: null } }, 'en-US').balance, '—')
  assert.deepEqual(personalBalances({ ...report, credit: { ...credit, unlimited: true } }, 'zh-CN'), {
    balance: '无限额度', detail: undefined,
  })
  assert.equal(personalBalances({ stats: [{ name: '钱包余额', value: '$7.25' }] }, 'en-US').balance, '$7.25')
})

test('personal summaries keep missing amounts out of totals and only link to supported personal filters', () => {
  const report = {
    period: { start_date: '2026-12-10', end_date: '2026-12-11' },
    timezone: range.timezone,
    daily_stats: [
      { requests: 0, cost: 0, tokens: 0 },
      { requests: 2, cost: null, tokens: 13 },
    ],
  }
  assert.deepEqual(personalSummary(report), { requests: 2, tokens: 13, cost: null, days: 1 })
  assert.equal(personalSummary({ ...report, daily_stats: [] }).requests, null)
  assert.deepEqual(query(personalPath(report, 'A+B')), {
    ...report.period,
    record_scope: 'dashboard',
    timezone: range.timezone,
    model: 'A+B',
  })
  assert.deepEqual(query(personalPath(report, undefined, '2026-12-11')), {
    ...report.period,
    record_scope: 'dashboard',
    start_date: '2026-12-11',
    timezone: range.timezone,
  })
  assert.deepEqual(
    query(drillPath('/dashboard/usage', range, { api_key_id: 'id-5', status: 'failed', provider: 'vendor' })),
    { ...range, api_key_id: 'id-5' },
  )
})

test('trend preserves zero failures, splits a missing point and scales micro-charges', () => {
  const points = [
    { failed: 0, cost: 0.00013 },
    { failed: null, cost: 0.00014 },
    { failed: 2, cost: 0 },
  ]
  assert.deepEqual(
    chartSeries(points, 'failed').points.map(p => p.y),
    [100, null, 0],
  )
  assert.equal(chartSeries(points, 'failed').paths.length, 2)
  const cost = chartSeries(points, 'cost')
  assert.ok(cost.limit >= 0.00014 && cost.limit < 0.0002)
  assert.equal(cost.points[2].y, 100)
})

test('reorganizing the sidebar preserves granted entries without adding other admin pages', () => {
  const menus = [
    {
      items: ['/admin/usage', '/dashboard/usage', '/admin/user-stats', '/dashboard', '/admin/usage'].map(
        href => ({ name: href, href }),
      ),
    },
  ]
  const links = admin =>
    workspaceNavigation(menus, admin, 'zh').flatMap(group => group.items.map(item => item.path))
  assert.deepEqual(links(false).sort(), ['/dashboard', '/dashboard/usage'])
  assert.deepEqual(
    links(true)
      .filter(p => p.startsWith('/admin'))
      .sort(),
    ['/admin/usage', '/admin/user-stats'],
  )
})

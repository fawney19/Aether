import type {
  OverviewAmount,
  OverviewRange,
  OverviewDashboardChartMetrics,
  OverviewDashboardCharts,
  OverviewMeta,
  OverviewDashboardSummary,
} from '@/api/overview'
import type { DashboardStatsResponse, DailyStatsResponse } from '@/api/dashboard'
import type { Dimension } from '../ui/trend'
import { recordRange } from '../../../src/utils/reporting/recordRange.ts'

export type Drill = 'provider' | 'model' | 'date'
export type ReportSort = 'requests' | 'failed' | 'amount' | 'date' | 'success'
export type ReportLocation = {
  query?: Record<string, string | null | (string | null)[]>
  onView: (patch: Record<string, string | undefined>) => void
}

// These parameters change the local presentation only. No summary is fetched
// again while inspecting a different dimension, ordering or page.
export function reportView(query: ReportLocation['query'] = {}, admin = true, hasFailures = false) {
  const key = (name: string) => (typeof query[name] === 'string' ? query[name] : '')
  const group = key('group_by')
  const dimension: Drill = group === 'date' || group === 'model' ? group : 'provider'
  const order = key('order_by')
  const priority = hasFailures ? 'failed' : 'requests'
  const sort: ReportSort =
    order === 'success' ||
    order === 'amount' ||
    order === 'requests' ||
    order === 'failed' ||
    (dimension === 'date' && order === 'date')
      ? order
      : dimension === 'date'
        ? 'date'
        : priority
  const direction: 'ascending' | 'descending' = key('order') === 'asc' ? 'ascending' : 'descending'
  const size = Number(key('report_size'))
  const page = Number(key('report_page'))
  const metric = key('metric')
  const field: Dimension =
    metric === 'response' ||
    metric === 'tokens' ||
    (admin && metric === 'failed') ||
    (!admin && metric === 'cost')
      ? metric
      : 'requests'
  return {
    dimension,
    sort,
    direction,
    field,
    pageSize: [10, 20, 50, 100].includes(size) ? size : 10,
    page: Number.isSafeInteger(page) && page > 0 ? page : 1,
  }
}
export type PeriodReport = {
  range: OverviewRange
  summary: OverviewDashboardChartMetrics
  coverage: OverviewMeta['coverage']
  generatedAt: string
  providers: OverviewDashboardCharts['providers']
  models: OverviewDashboardCharts['models']
  days: (OverviewDashboardCharts['series'][number] & { label: string; range: OverviewRange })[]
}
export type TodayReport = Pick<
  OverviewDashboardSummary,
  'today' | 'total' | 'users' | 'stats_since' | 'timezone' | 'generated_at' | 'today_from' | 'concurrency'
>
export type PersonalReport = Pick<
  DashboardStatsResponse,
  'today' | 'stats' | 'monthly_cost' | 'api_keys' | 'cache_stats' | 'token_breakdown' | 'period' | 'credit'
>

type Amount = {
  value: number | null
  status: 'known' | 'partial' | 'estimated' | 'estimated-partial' | 'unknown'
  currency: string
}
export function billable(amount?: OverviewAmount | null): Amount {
  const currency = amount?.currency || 'USD'
  if (
    !amount ||
    amount.value == null ||
    !String(amount.value).trim() ||
    !Number.isFinite(Number(amount.value)) ||
    !['known', 'estimated', 'known_subtotal', 'estimated_subtotal'].includes(amount.status)
  ) {
    return { value: null, status: 'unknown', currency }
  }
  const status =
    amount.status === 'known_subtotal'
      ? 'partial'
      : amount.status === 'estimated_subtotal'
        ? 'estimated-partial'
        : amount.status === 'estimated'
          ? 'estimated'
          : 'known'
  return { value: Number(amount.value), status, currency }
}
export function displayMoney(amount: Amount, locale: string) {
  if (amount.value === null) return '—'
  const digits = Math.abs(amount.value) < 0.01 ? 8 : 4
  const style = /^[A-Z]{3}$/.test(amount.currency)
    ? { style: 'currency' as const, currency: amount.currency, currencyDisplay: 'narrowSymbol' as const }
    : {}
  return new Intl.NumberFormat(locale, {
    ...style,
    minimumFractionDigits: 2,
    maximumFractionDigits: digits,
  }).format(amount.value)
}
export function personalBalances(report: PersonalReport, locale: string) {
  const zh = locale.startsWith('zh')
  const unlimited = zh ? '无限额度' : 'Unlimited'
  const credit = report.credit
  if (!credit) {
    // Old gateways exposed only the localized card.
    const card = report.stats.find(s => s.name === '钱包余额')
    const split = card?.subValue === card?.value ? undefined : card?.subValue
    return {
      balance: card?.value === '无限额度' ? unlimited : (card?.value ?? '—'),
      detail: zh ? split : split?.replace('套餐额度', 'Plan').replace('钱包余额', 'Wallet'),
    }
  }
  if (credit.unlimited) return { balance: unlimited, detail: undefined }
  const money = (value: number | null) =>
    value == null || !Number.isFinite(value)
      ? '—'
      : displayMoney({ value, status: 'known', currency: credit.currency ?? 'USD' }, locale)
  return {
    balance: money(credit.total_available_balance),
    detail: [
      (zh ? '套餐额度 ' : 'Plan ') + money(credit.package_balance),
      (zh ? '钱包余额 ' : 'Wallet ') + money(credit.wallet_balance),
    ].join(' · '),
  }
}

export function percentOf(value: number | null | undefined, locale: string) {
  if (value == null || !Number.isFinite(value) || value < 0 || value > 1) return '—'
  const fmt = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 2 })
  if (value > 0 && value < 0.0001) return '<' + fmt.format(0.0001)
  if (value > 0.9999 && value < 1) return '>' + fmt.format(0.9999)
  return fmt.format(value)
}
export function success(row: Pick<OverviewDashboardChartMetrics, 'success_rate'>) {
  return row.success_rate?.denominator > 0 ? row.success_rate.numerator / row.success_rate.denominator : null
}

export type ReportRow = {
  dimension: Drill
  key: string
  name: string | null
  range: OverviewRange
  identity: 'provider_id' | 'provider' | 'model' | null
  id: string | null
  requests: number
  failed: number
  cancelled: number
  amount: Amount
  success: number
  terminal: number
}

function addAmount(a: Amount, b: Amount): Amount {
  if (a.currency !== b.currency || a.currency === '') return { value: null, currency: '', status: 'unknown' }
  const partial = [a, b].some(
    m => m.status === 'unknown' || m.status === 'partial' || m.status === 'estimated-partial',
  )
  const estimate = [a, b].some(m => m.status === 'estimated' || m.status === 'estimated-partial')
  if (a.value === null && b.value === null) return a
  return {
    currency: a.currency,
    value: (a.value ?? 0) + (b.value ?? 0),
    status: estimate ? (partial ? 'estimated-partial' : 'estimated') : partial ? 'partial' : 'known',
  }
}

/** The charts API groups models by (date, model). Sum terminal counts before
 * computing a rate, never average daily percentages. Providers are already aggregated. */
export function reportRows(report: PeriodReport, by: Drill): ReportRow[] {
  const rows = new Map<string | null, ReportRow>()
  function collect(
    key: string | null,
    name: string | null,
    metrics: OverviewDashboardChartMetrics,
    identity: ReportRow['identity'],
    range: OverviewRange,
  ) {
    const amount = billable(metrics.billable_amount)
    const row = rows.get(key)
    if (row) {
      row.requests += metrics.request_count
      row.failed += metrics.failed_request_count
      row.cancelled += metrics.cancelled_request_count
      row.success += metrics.success_rate.numerator
      row.terminal += metrics.success_rate.denominator
      row.amount = addAmount(row.amount, amount)
      return
    }
    rows.set(key, {
      dimension: by,
      key: JSON.stringify([by, key]),
      name,
      range,
      identity,
      id: key,
      requests: metrics.request_count,
      failed: metrics.failed_request_count,
      cancelled: metrics.cancelled_request_count,
      success: metrics.success_rate.numerator,
      terminal: metrics.success_rate.denominator,
      amount,
    })
  }
  if (by === 'provider') {
    for (const row of report.providers) {
      // The historical query uses the provider name when its id was never recorded.
      const key = row.id
      const fallback = !identifiable(key)
      collect(
        key,
        identifiable(row.label) ? row.label : fallback ? null : key,
        row,
        fallback ? null : key === row.label ? 'provider' : 'provider_id',
        report.range,
      )
    }
  } else if (by === 'model') {
    for (const row of report.models)
      collect(
        row.id,
        identifiable(row.label) ? row.label : identifiable(row.id) ? row.id : null,
        row,
        identifiable(row.id) ? 'model' : null,
        report.range,
      )
  } else {
    for (const row of report.days) collect(row.bucket_start, row.label, row, null, row.range)
  }
  return Array.from(rows.values())
}

export function identifiable(value: string | null | undefined) {
  return !!value?.trim() && !['unknown', 'unknow', 'pending', '__all__'].includes(value.trim().toLowerCase())
}
export function orderRows(
  rows: ReportRow[],
  sort: ReportSort,
  direction: 'ascending' | 'descending' = 'descending',
) {
  const field = (row: ReportRow) => {
    if (sort === 'amount') return row.amount.value
    if (sort === 'date') return Date.parse(row.range.from)
    if (sort === 'success') return row.terminal ? row.success / row.terminal : null
    return row[sort]
  }
  return [...rows].sort((a, b) => {
    const left = field(a),
      right = field(b)
    if (left == null || right == null)
      return left == null ? (right == null ? b.requests - a.requests : 1) : -1
    return (
      (direction === 'ascending' ? left - right : right - left) ||
      b.requests - a.requests ||
      (a.name ?? '').localeCompare(b.name ?? '')
    )
  })
}
export type Target =
  '/admin/usage' | '/admin/cost-analysis' | '/admin/operations' | '/admin/user-stats' | '/dashboard/usage'
type Filter = {
  status?: 'failed' | 'cancelled' | 'active'
  provider_id?: string
  provider?: string
  model?: string
  api_key_id?: string
  is_stream?: boolean
}
export function drillPath(path: Target, range: OverviewRange, filters: Filter = {}) {
  const times = path.endsWith('/usage') ? recordRange(range.from, range.to) : range
  const query = new URLSearchParams({ from: times.from, to: times.to, timezone: range.timezone })
  for (const [key, value] of Object.entries(filters)) {
    if (value == null || value === '') continue
    if (path === '/dashboard/usage' && !['model', 'api_key_id'].includes(key)) continue
    query.set(key, String(value))
  }
  return path + '?' + query
}
export function rowPath(row: ReportRow, failed = false) {
  if (!row.identity && row.dimension !== 'date') return null
  if (
    !Number.isFinite(Date.parse(row.range.from)) ||
    !(Date.parse(row.range.from) < Date.parse(row.range.to))
  )
    return null
  const filter: Filter = failed ? { status: 'failed' } : {}
  if (row.id && row.identity) filter[row.identity] = row.id
  return drillPath('/admin/usage', row.range, filter)
}

/** A share comparison is reliable only when the provider rows reconcile to
 * the same period as the summary. A concentration is not a cause. */
export function failureFocus(report: PeriodReport) {
  const { request_count: total, failed_request_count: failed } = report.summary
  if (!total || !failed || report.coverage.unrecoverable_bucket_count || report.providers.length < 2)
    return null
  const rows = reportRows(report, 'provider')
  const [lead, next] = orderRows(rows, 'failed')
  if (!lead?.name || !next || lead.failed <= next.failed || lead.failed > lead.requests) return null
  if (rows.reduce((n, r) => n + r.failed, 0) !== failed || rows.reduce((n, r) => n + r.requests, 0) !== total)
    return null
  const path = rowPath(lead, true)
  if (!path) return null
  return {
    provider: lead.name,
    requests: lead.requests,
    share: lead.requests / total,
    failed: lead.failed,
    totalFailed: failed,
    path,
  }
}

export type PersonalPeriod = Pick<DailyStatsResponse, 'period' | 'model_summary' | 'daily_stats'> & {
  timezone: string
}

export function personalPath(report: PersonalPeriod, model?: string, day?: string) {
  const q = new URLSearchParams({
    record_scope: 'dashboard',
    start_date: day ?? report.period.start_date,
    end_date: day ?? report.period.end_date,
    timezone: report.timezone,
  })
  if (model) q.set('model', model)
  return '/dashboard/usage?' + q
}

export function personalSummary(report: PersonalPeriod) {
  const rows = report.daily_stats
  const sum = (key: 'requests' | 'cost' | 'tokens') =>
    rows.length && rows.every(row => Number.isFinite(row[key]))
      ? rows.reduce((value, row) => value + row[key], 0)
      : null
  return {
    requests: sum('requests'),
    tokens: sum('tokens'),
    cost: sum('cost'),
    days: rows.filter(day => day.requests > 0).length,
  }
}

export function scopeName(range: OverviewRange, locale: string) {
  const fmt = new Intl.DateTimeFormat(locale, {
    timeZone: range.timezone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  })
  const start = fmt.format(new Date(range.from))
  const end = fmt.format(new Date(Date.parse(range.to) - 1))
  return (start === end ? start : start + ' – ' + end) + ' · ' + range.timezone
}

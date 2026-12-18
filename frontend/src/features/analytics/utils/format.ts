import type { Amount, Channel, Contribution, DailyReport, Dimension, Totals } from '@/api/dailyInsights'
import { zonedInput } from '@/utils/dateRange'

export interface ReportColumn<Row> {
  label: string
  display: (row: Row) => string
  tone?: (row: Row) => string
  primary?: boolean
}

export type Translate = (chinese: string, english: string) => string
const number = new Intl.NumberFormat('en-US', { maximumFractionDigits: 0 })
const dollars = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })
const compactMoney = new Intl.NumberFormat('en-US', {
  style: 'currency', currency: 'USD', minimumFractionDigits: 2, maximumFractionDigits: 8,
})

export const count = (n: number | null) => n == null ? '—' : number.format(n)
export const ms = (n: number | null) => n == null ? '—' : `${count(n)} ms`
export const asNumber = (v: Amount | number | undefined) => v == null || !Number.isFinite(Number(v)) ? null : Number(v)
export function usd(v: Amount | number | undefined, signed = false) {
  const n = asNumber(v)
  return n == null ? '—' : (signed && n > 0 ? '+' : '') + (Math.abs(n) >= 1 ? dollars : compactMoney).format(n)
}
export function pct(n: number | null, signed = false) {
  if (n == null || !Number.isFinite(n)) return '—'
  return `${(signed && n > 0 ? '+' : '') + Number((n * 100).toFixed(2))}%`
}
export function divide(n: number | null, d: number) {
  return n != null && d > 0 ? n / d : null
}
export function unitPrice(day: Totals) {
  if (day.priced + day.voided !== day.requests) return null
  const n = asNumber(day.billable)
  return n != null && day.requests ? n * 1000 / day.requests : null
}
export function perDayChange(current: number | null, previous: number | null) {
  return current != null && previous != null && previous > 0 ? (current - previous) / previous : null
}
export function terminalRate(day: Channel) {
  return divide(day.final_success, day.final_success + day.final_failed)
}
export const dimensionNames = (t: Translate): Record<Dimension, string> => ({
  model: t('模型', 'Model'), api_key: 'API Key', project: t('项目', 'Project'),
  department: t('部门', 'Department'), provider: t('渠道', 'Provider'), member: t('成员', 'Member'),
})

export function groupLabel(row: Contribution, t: Translate) {
  return row.other ? t('其余分组', 'Remaining groups') : row.label || row.id || t('未分配', 'Unassigned')
}
export function shiftDate(day: string, delta: number) {
  return new Date(Date.parse(`${day}T00:00:00Z`) + delta * 86400000).toISOString().slice(0, 10)
}
export function lastClosedDay(timezone: string, now = new Date()) {
  return shiftDate(zonedInput(now, timezone).slice(0, 10), -1)
}
export function isClosedDay(day: string, timezone: string) {
  return /^\d{4}-\d{2}-\d{2}$/.test(day) && Number.isFinite(Date.parse(day)) && shiftDate(day, 0) === day &&
    day >= '1971-01-01' && day <= lastClosedDay(timezone)
}
export function usageRange(report: Pick<DailyReport, 'from' | 'until' | 'timezone'>) {
  return { from: report.from, to: report.until, timezone: report.timezone }
}

export function groupUsageLink(report: DailyReport, row: Contribution) {
  if (!row.id || row.other) return null
  const fields: Partial<Record<Dimension, string>> = { model: 'model', api_key: 'api_key_id', member: 'user_id', provider: 'provider_id' }
  const field = fields[report.group_by]
  if (!field) return null
  return {
    path: report.scope === 'personal' ? '/dashboard/usage' : '/admin/usage',
    query: { ...usageRange(report), [field]: row.id },
  }
}
export function validateBudget(value: string) {
  return /^\d{1,12}(\.\d{1,8})?$/.test(value) && Number(value) > 0
}

export function errorText(e: unknown, fallback: string) {
  const cause = e as { response?: { data?: { detail?: string } } }
  return cause.response?.data?.detail || fallback
}

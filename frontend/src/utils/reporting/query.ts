import type { LocationQuery, LocationQueryRaw } from 'vue-router'
import type { OverviewQuery, OverviewRange } from '@/api/overview'
import { browserTimezone, isTimezone, zonedInput, zonedInstant } from '@/utils/dateRange'

export function queryString(query: LocationQuery, key: string): string {
  const value = query[key]
  return (Array.isArray(value) ? value[0] : value) ?? ''
}

export function presetRange(preset: string, timezone = browserTimezone(), now = new Date()): OverviewRange {
  now = new Date(Math.floor(now.getTime() / 1000) * 1000)
  let start = now.getTime() - 7 * 86_400_000
  if (preset === 'last1hour') start = now.getTime() - 3_600_000
  if (preset === 'last24hours') start = now.getTime() - 86_400_000
  if (preset === 'last30days') start = now.getTime() - 30 * 86_400_000
  if (preset === 'last90days') start = now.getTime() - 90 * 86_400_000
  if (preset === 'today') {
    const midnight = zonedInstant(`${zonedInput(now, timezone).slice(0, 10)}T00:00`, timezone)
    if (midnight) start = Date.parse(midnight)
  }
  return { from: new Date(start).toISOString(), to: now.toISOString(), timezone }
}

export function rangeFromQuery(query: LocationQuery, fallback: OverviewRange): OverviewRange {
  const from = queryString(query, 'from')
  const to = queryString(query, 'to')
  const timezone = queryString(query, 'timezone') || fallback.timezone
  if (from && to && Number.isFinite(Date.parse(from)) && Date.parse(from) < Date.parse(to) && isTimezone(timezone)) {
    return { from: new Date(from).toISOString(), to: new Date(to).toISOString(), timezone }
  }
  if (!from && !to && isTimezone(timezone)) {
    const startDate = queryString(query, 'start_date')
    const endDate = queryString(query, 'end_date')
    const shiftDate = (date: string, days: number) => new Date(Date.parse(`${date}T00:00:00Z`) + days * 86_400_000).toISOString().slice(0, 10)
    if (/^\d{4}-\d{2}-\d{2}$/.test(startDate) && /^\d{4}-\d{2}-\d{2}$/.test(endDate) && Number.isFinite(Date.parse(`${endDate}T00:00:00Z`))) {
      const start = zonedInstant(`${startDate}T00:00`, timezone)
      const end = zonedInstant(`${shiftDate(endDate, 1)}T00:00`, timezone)
      if (start && end && start < end) return { from: start, to: end, timezone }
    }
    const preset = queryString(query, 'preset')
    const legacyDays: Record<string, number> = { today: 1, yesterday: 1, last7days: 7, last30days: 30, last90days: 90 }
    if (legacyDays[preset]) {
      const today = zonedInput(new Date(fallback.to), timezone).slice(0, 10)
      const endDate = preset === 'yesterday' ? today : shiftDate(today, 1)
      const start = zonedInstant(`${shiftDate(endDate, -legacyDays[preset])}T00:00`, timezone)
      const end = zonedInstant(`${endDate}T00:00`, timezone)
      if (start && end) return { from: start, to: end, timezone }
    }
    if (['last1hour', 'last24hours'].includes(preset)) return presetRange(preset, timezone, new Date(fallback.to))
  }
  return fallback
}

export function rangeQuery(range: OverviewRange): LocationQueryRaw {
  return { from: range.from, to: range.to, timezone: range.timezone }
}

export function usageQuery(query: OverviewQuery): OverviewQuery {
  const { search: _search, account_status: _account, usage_status: _usage, sort: _sort, order: _order, offset: _offset, limit: _limit, group_by: _group, ...filters } = query
  return filters
}

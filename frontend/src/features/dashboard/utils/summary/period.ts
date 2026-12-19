import type { LocationQuery, LocationQueryRaw } from 'vue-router'
import type { DateRangeParams, PeriodValue } from '@/types/dateRange'
import { getDateRangeFromPeriod, isTimezone, offsetForZone } from '@/utils/dateRange'
import { queryString } from '@/utils/reporting/query'

const choices: PeriodValue[] = ['today', 'yesterday', 'last7days', 'last30days', 'last90days']

function validDay(value: string) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false
  const day = Date.parse(`${value}T00:00:00Z`)
  return Number.isFinite(day) && new Date(day).toISOString().slice(0, 10) === value
}

// Keep a calendar selection on back navigation. The links to request records
// freeze its actual boundaries, including the UTC offset on each selected date.
export function dashboardPeriod(query: LocationQuery): DateRangeParams {
  const preset = queryString(query, 'preset')
  const start = queryString(query, 'start_date')
  const end = queryString(query, 'end_date')
  const zone = queryString(query, 'timezone')
  const granularity = 'day'
  const defaults = getDateRangeFromPeriod(choices.find(item => item === preset) ?? 'last7days')
  if (zone && isTimezone(zone) && zone !== defaults.timezone) {
    defaults.timezone = zone
    defaults.tz_offset_minutes = offsetForZone(zone)
  }
  if (!preset && validDay(start) && validDay(end) && start <= end) {
    delete defaults.preset
    return { ...defaults, start_date: start, end_date: end, granularity }
  }
  return { ...defaults, granularity }
}

export function periodQuery(previous: LocationQuery, value: DateRangeParams): LocationQueryRaw {
  return {
    ...previous, preset: value.preset, start_date: value.start_date, end_date: value.end_date,
    granularity: undefined, timezone: value.timezone, report_page: undefined,
  }
}

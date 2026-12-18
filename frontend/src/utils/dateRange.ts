import type { DateRangeParams, PeriodValue } from '@/types/dateRange'

export function browserTimezone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
}

export function isTimezone(value: string): boolean {
  try { new Intl.DateTimeFormat('en-US', { timeZone: value }).format(); return true } catch { return false }
}

export function zonedInput(instant: string | Date, timezone: string): string {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone: timezone, year: 'numeric', month: '2-digit', day: '2-digit',
    hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
  }).formatToParts(new Date(instant))
  const part = (key: string) => parts.find(p => p.type === key)?.value ?? ''
  return `${part('year')}-${part('month')}-${part('day')}T${part('hour')}:${part('minute')}`
}

export function zonedInstant(value: string, timezone: string): string | null {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value) || !isTimezone(timezone)) return null
  const wall = Date.parse(`${value}:00Z`)
  if (!Number.isFinite(wall)) return null
  // Probe both sides of a DST transition. Gaps are invalid; repeated times choose the earlier instant.
  const offsets = new Set<number>()
  for (const hours of [-36, -12, 0, 12, 36]) {
    const probe = wall + hours * 3_600_000
    const formatted = Date.parse(`${zonedInput(new Date(probe), timezone)}:00Z`)
    offsets.add(formatted - probe)
  }
  const candidates = [...offsets].map(offset => wall - offset)
    .filter(candidate => zonedInput(new Date(candidate), timezone) === value).sort((a, b) => a - b)
  const candidate = candidates[0]
  return candidate === undefined ? null : new Date(candidate).toISOString()
}

/** The calendar-based usage endpoints accept one UTC offset in minutes.
 * Use the selected zone even when a report is opened in another time zone. */
export function offsetForZone(zone: string, at = new Date()): number {
  const wall = Date.parse(zonedInput(at, zone) + ':00Z')
  return wall / 60_000 - Math.floor(at.getTime() / 60_000)
}

function getTimezoneParams() {
  const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const tz_offset_minutes = -new Date().getTimezoneOffset()
  return { timezone, tz_offset_minutes }
}

/**
 * 根据时间段值计算日期范围
 */
export function getDateRangeFromPeriod(period: PeriodValue): DateRangeParams {
  switch (period) {
    case 'today':
    case 'yesterday':
    case 'last7days':
    case 'last30days':
    case 'last90days':
      return {
        preset: period,
        ...getTimezoneParams()
      }
    default:
      return {} // 返回空对象表示不过滤时间
  }
}

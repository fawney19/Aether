import type { LocationQuery } from 'vue-router'
import { describe, expect, it } from 'vitest'
import { offsetForZone } from '@/utils/dateRange'
import { dashboardPeriod, periodQuery } from '../period'
import { dashboardChartRange, dayRange } from '../charts'

describe('dashboard reporting period', () => {
  it('preserves unrelated options, removes stale calendar bounds and restores the selected preset', () => {
    const value = dashboardPeriod({ preset: 'last90days', timezone: 'Pacific/Auckland' })
    const saved = periodQuery({ start_date: '2026-09-01', end_date: '2026-10-01', tab: 'compare', granularity: 'hour', report_page: '4' }, value)
    expect(saved).toMatchObject({ preset: 'last90days', timezone: 'Pacific/Auckland', tab: 'compare' })
    expect(saved.start_date).toBeUndefined()
    expect(saved.end_date).toBeUndefined()
    expect(saved.granularity).toBeUndefined()
    expect(saved.report_page).toBeUndefined()
    expect(value.granularity).toBe('day')
  })

  it('passes the chosen timezone offset to fixed-offset dashboards and personal records', () => {
    expect(dashboardPeriod({ preset: 'last30days', timezone: 'Asia/Kathmandu' }).tz_offset_minutes).toBe(345)
    expect(dashboardPeriod({ start_date: '2026-01-02', end_date: '2026-01-09', timezone: 'Asia/Shanghai' }).tz_offset_minutes).toBe(480)
    expect(offsetForZone('America/New_York', new Date('2026-01-01T00:00:59.999Z'))).toBe(-300)
    expect(offsetForZone('America/New_York', new Date('2026-07-01T00:00:08Z'))).toBe(-240)
  })

  it('uses inclusive start and end dates but links to a half-open day through DST', () => {
    const period = dashboardPeriod({ start_date: '2026-03-07', end_date: '2026-03-09', timezone: 'America/New_York' })
    expect(period.preset).toBeUndefined()
    expect(periodQuery({ preset: 'last30days' }, period).preset).toBeUndefined()
    const range = dashboardChartRange(period)
    expect(range).toEqual({ from: '2026-03-07T05:00:00.000Z', to: '2026-03-10T04:00:00.000Z', timezone: 'America/New_York' })
    expect(dayRange('2026-03-08T05:00:00.000Z', range)).toEqual({
      from: '2026-03-08T05:00:00.000Z', to: '2026-03-09T04:00:00.000Z', timezone: 'America/New_York',
    })
  })

  it('falls back to seven days on invalid dates, reversed ranges or unknown shortcuts', () => {
    const invalid: LocationQuery[] = [
      { start_date: '2026-02-29', end_date: '2026-03-01' },
      { start_date: '2026-12-02', end_date: '2026-12-01' },
      { preset: 'all', timezone: 'Unknown/Invalid' },
    ]
    for (const query of invalid) {
      const value = dashboardPeriod(query)
      expect(value.preset).toBe('last7days')
      expect(value.timezone).not.toBe('Unknown/Invalid')
      expect(value.start_date).toBeUndefined()
      expect(value.end_date).toBeUndefined()
    }
  })
})

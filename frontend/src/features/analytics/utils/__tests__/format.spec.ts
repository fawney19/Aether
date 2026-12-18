import { describe, expect, it } from 'vitest'
import { csvCell, reportCsv } from '../export'
import { groupUsageLink, isClosedDay, lastClosedDay, pct, terminalRate, unitPrice, usageRange, usd, validateBudget } from '../format'
import { dailyFixture, channelFixture } from '../../__tests__/fixture'

const en = (_: string, text: string) => text

describe('daily reporting conventions', () => {
  it('uses a local closed day and a half-open UTC drilldown over DST', () => {
    expect(lastClosedDay('Asia/Shanghai', new Date('2026-05-01T16:00:00Z'))).toBe('2026-05-01')
    expect(isClosedDay('2025-02-29', 'UTC')).toBe(false)
    expect(isClosedDay('', 'UTC')).toBe(false)
    expect(usageRange({
      from: '2025-03-09T05:00:00.000Z', until: '2025-03-10T04:00:00.000Z', timezone: 'America/New_York',
    })).toEqual({
      from: '2025-03-09T05:00:00.000Z', to: '2025-03-10T04:00:00.000Z', timezone: 'America/New_York',
    })
    const daily = dailyFixture('personal', 'api_key')
    expect(groupUsageLink(daily, daily.groups[1])).toMatchObject({ path: '/dashboard/usage',
      query: { api_key_id: 'api_key-1', from: '2026-01-13T16:00:00.000Z', to: '2026-01-14T16:00:00.000Z' } })
    expect(groupUsageLink(dailyFixture('installation', 'department'), daily.groups[1])).toBeNull()
  })
  it('retains small charges and distinguishes missing samples from actual zeros', () => {
    expect(usd('0.00000001')).toBe('$0.00000001')
    expect(usd('581.71428571')).toBe('$581.71')
    expect(usd(null)).toBe('—')
    expect(usd('0')).toBe('$0.00')
    expect(pct(null)).toBe('—')
    const d = dailyFixture().series[0]
    expect(unitPrice(d)).toBe(10)
    expect(unitPrice({ ...d, priced: 0 })).toBeNull()
    const c = channelFixture().series[0]
    expect(terminalRate({ ...c, cancelled: 10 })).toBe(199 / 200)
    expect(terminalRate({ ...c, final_failed: 0, final_success: 0 })).toBeNull()
  })
  it('validates the same positive 12+8 USD precision as budget writes', () => {
    for (const value of ['0', '0.0000000001', '10e3', '1234567890123', '-5', '1.']) expect(validateBudget(value)).toBe(false)
    for (const value of ['0.00000001', '999999999999.99999999', '100']) expect(validateBudget(value)).toBe(true)
  })
  it('escapes spreadsheet formulas, quotes and line breaks while preserving ledger precision', () => {
    expect(csvCell(' =1')).toBe('"\' =1"')
    expect(csvCell('-0.00000001')).toBe('"-0.00000001"')
    expect(csvCell('A"\nB')).toBe('"A""\nB"')
    const report = dailyFixture()
    report.groups[0].label = '@SUM(A1)'
    report.series[0].billable = '999999999999.99999999'
    const csv = reportCsv(report, en)
    expect(csv.startsWith('\uFEFF')).toBe(true)
    expect(csv).toContain('"\'@SUM(A1)"')
    expect(csv).toContain('"999999999999.99999999"')
    expect(csv).toContain('"Selected day response P95 (ms)","1830"')
    expect(csv).toContain('"First byte samples","First byte total (ms)"')
    expect(csv).toContain('"Previous requests","Requests","Previous billable","Billable"')
    const channel = channelFixture()
    channel.gaps = [channel.date]
    const lines = reportCsv(channel, en).split('\r\n').slice(2)
    const headers = lines[0].split(',').map(s => JSON.parse(s))
    const values = lines[channel.series.length + 3].split(',').map(s => JSON.parse(s))
    expect(values.length).toBe(headers.length)
    expect(values[headers.indexOf('Recorded upstream cost')]).toBe('10')
    expect(values[headers.indexOf('Attempt P95 (ms)')]).toBe('800')
    expect(values[headers.indexOf('Failed attempts')]).toBe('9')
    expect(values[headers.indexOf('History gap')]).toBe('true')
    expect(lines[lines.length - 1]).toContain('"Atlas","p1","Nova","p2","8"')
    expect(csv).toContain('"Recharge debit change","5.25000000"')
    expect(values[headers.indexOf('All providers')]).toBe('false')
  })
})

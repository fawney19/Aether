import { describe, expect, it } from 'vitest'
import { formatRecordDate, formatRecordShortDate, formatRecordTime } from '../usageRecordDisplay'

describe('request times in a reporting timezone', () => {
  it('shows the same instant under the selected calendar day on mobile and desktop', () => {
    for (const recorded of ['2026-12-09T16:00:01Z', '2026-12-09T16:00:01', '2026-12-09T11:00:01-05:00', '2026-12-10T00:00:01+08:00']) {
      expect(formatRecordDate(recorded, 'Asia/Shanghai')).toBe('2026-12-10')
      expect(formatRecordShortDate(recorded, 'Asia/Shanghai')).toBe('12-10')
      expect(formatRecordTime(recorded, 'Asia/Shanghai')).toBe('00:00:01')
      expect(formatRecordDate(recorded, 'America/New_York')).toBe('2026-12-09')
      expect(formatRecordTime(recorded, 'America/New_York')).toBe('11:00:01')
    }
  })

  it('honors daylight saving transitions and leaves invalid dates blank', () => {
    expect(formatRecordTime('2026-03-08T06:59:59Z', 'America/New_York')).toBe('01:59:59')
    expect(formatRecordTime('2026-03-08T07:00:00Z', 'America/New_York')).toBe('03:00:00')
    expect(formatRecordTime('not-a-date', 'UTC')).toBe('—')
    expect(formatRecordDate('', 'UTC')).toBe('—')
  })
})

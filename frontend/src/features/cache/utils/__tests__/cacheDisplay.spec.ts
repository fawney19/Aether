import { describe, expect, it } from 'vitest'
import type { CacheConfig, CacheStats } from '@/api/cache'
import { reservationDisplay } from '../cacheDisplay'

const config = {
  cache_reservation_ratio: 0.3,
  dynamic_reservation: {
    enabled: true,
    config: { stable_min_reservation: 0.1, stable_max_reservation: 0.35, probe_reservation: 0.1 },
  },
} as CacheConfig

describe('cache reservation display', () => {
  it('labels the configured probe when the gateway omits a live ratio', () => {
    expect(reservationDisplay(config, {} as CacheStats))
      .toEqual({ range: '10–35%', label: 'ui.probe', value: '10%' })
    expect(reservationDisplay(config, { cache_reservation_ratio: 0 } as CacheStats))
      .toEqual({ range: '10–35%', label: 'ui.current', value: '0%' })
  })

  it('keeps unavailable or non-finite ratios out of percentage calculations', () => {
    expect(reservationDisplay(null, null)).toMatchObject({ range: '—', value: '—' })
    const fixed = { ...config, dynamic_reservation: undefined }
    expect(reservationDisplay(fixed, { cache_reservation_ratio: NaN } as CacheStats))
      .toMatchObject({ range: '30%', value: '—' })
  })
})

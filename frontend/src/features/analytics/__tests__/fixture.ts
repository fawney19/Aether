import type { Channel, ChannelReport, CostScope, DailyReport, Day, Dimension } from '@/api/dailyInsights'
import { shiftDate } from '../utils/format'

const date = '2026-01-14'
export function dailyFixture(scope: CostScope = 'installation', group: Dimension = 'model', end = date): DailyReport {
  const series = [10, 13, 11, 15, 12, 16, 21, 19, 15, 18, 24, 19, 21, 28].map((value, i): Day => ({
    day: shiftDate(end, i - 13), complete: true, history_gap: false,
    requests: 100 * value, succeeded: 100 * value - 6, failed: 4, cancelled: 2,
    settled: 100 * value, priced: 100 * value, voided: 0, allocated: 100 * value, measured: 100 * value,
    input_tokens: 2000 * value, output_tokens: 400 * value, total_tokens: 2400 * value,
    cache_read_tokens: 900 * value, cache_write_tokens: 70 * value,
    rated: String(value * 1.25), billable: String(value), quota: String(value / 4), gift: '1',
    recharge: String(value * .75 - 1), overdraft: '0', wallet_consumed: String(value * .75),
    wallet_debit: String(value * .75), first_byte_samples: 100 * value, first_byte_sum_ms: 32000 * value,
    response_samples: 100 * value, response_sum_ms: 85000 * value, cache_samples: 10, cache_full: '4',
    cache_read: '0.008', cache_write: '0.2',
  }))
  const labels: Record<Dimension, string[]> = {
    model: ['alpha-4', 'beta-3', 'gamma-2'], api_key: ['Production', 'Preview', 'Staging'],
    project: ['Search', 'Commerce', 'Lab'], department: ['Platform', 'Growth', 'Support'],
    provider: ['Atlas', 'Nova', 'Cedar'], member: ['Lin', 'Wang', 'He'],
  }
  return {
    date: end, scope, currency: 'USD', timezone: 'Asia/Shanghai', generated_at: '2026-01-15T01:00:00Z',
    from: `${shiftDate(end, -1)}T16:00:00.000Z`, until: `${end}T16:00:00.000Z`,
    group_by: group, series, latency_p95_ms: 1830, first_byte_p95_ms: 445,
    allocation_change: { quota: '1.75000000', gift: '0.00000000', recharge: '5.25000000', overdraft: '0.00000000' },
    change: { delta: '7.00000000', volume: '7', per_request: '0' },
    groups: labels[group].map((label, i) => {
      const old = [10, 5, 6][i]
      const amount = [14, 7, 7][i]
      return {
        id: group === 'model' ? label : `${group}-${i}`, label, other: false,
        current: { ...series[13], requests: 100 * amount, priced: amount * 100, billable: String(amount) },
        previous: { ...series[12], requests: 100 * old, priced: old * 100, billable: String(old) },
        change: { delta: String(amount - old), volume: String(amount - old), per_request: '0' },
      }
    }),
    budget: { limit: '500.00000000', spent: '242', complete: true, remaining_days: 17, remaining: '258',
      daily_allowance: '15.17647058', forecast: '591.71428571', projected_excess: '91.71428571', sample_days: 7 },
  }
}

export function channelFixture(end = date): ChannelReport {
  const series = [4, 6, 8, 5, 7, 10, 8].map((value, i): Channel => ({
    day: shiftDate(end, i - 6), provider_id: null, label: null, attempts: 200 + value,
    attempt_success: 199, attempts_failed: value + 1, first_attempts: 200, first_success: 199 - value,
    retried: value, recovered: value, final_success: 199, final_failed: 1, cancelled: 0,
    missing_trace: 0, latency_samples: 200 + value, latency_p95_ms: value * 100, first_byte_samples: 199,
    first_byte_p95_ms: 125 + value * 15, upstream_cost: String(10 + value * 0.5),
    cost_samples: 199, final_requests: 200, rate_limited: value, upstream_errors: 1,
  }))
  return { date: end, series, timezone: 'Asia/Shanghai', generated_at: '2026-01-15T01:00:00Z',
    recoveries: [{ from_id: 'p1', from_name: 'Atlas', to_id: 'p2', to_name: 'Nova', requests: 8 }],
    gaps: [],
    providers: series.slice(-2).flatMap(d => [
      { ...d, provider_id: 'p1', label: 'Atlas', attempts: 200, attempt_success: 199 - d.retried,
        latency_samples: 200, first_byte_samples: 199 - d.retried, final_requests: 200 - d.retried,
        upstream_cost: '10', cost_samples: 199 - d.retried },
      { ...d, provider_id: 'p2', label: 'Nova', attempts: d.retried, attempt_success: d.retried, attempts_failed: 0,
        first_attempts: 0, first_success: 0, retried: 0, recovered: 0, final_success: 0, final_failed: 0,
        latency_samples: d.retried, first_byte_samples: d.retried, cost_samples: d.retried, final_requests: d.retried,
        upstream_cost: String(d.retried * .5), rate_limited: 0, upstream_errors: 0 },
    ]) }
}

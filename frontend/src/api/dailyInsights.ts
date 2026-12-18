import apiClient from './client'

export type Dimension = 'model' | 'api_key' | 'project' | 'department' | 'member' | 'provider'
export type CostScope = 'personal' | 'installation'
export type View = CostScope | 'channels'
export type Amount = string | null

export interface DayQuery {
  date: string
  timezone: string
}

export interface Totals {
  requests: number
  succeeded: number
  failed: number
  cancelled: number
  settled: number
  priced: number
  voided: number
  allocated: number
  measured: number
  input_tokens: number
  output_tokens: number
  total_tokens: number
  cache_read_tokens: number
  cache_write_tokens: number
  rated: Amount
  billable: Amount
  quota: Amount
  gift: Amount
  recharge: Amount
  overdraft: Amount
  wallet_consumed: Amount
  wallet_debit: Amount
  first_byte_samples: number
  first_byte_sum_ms: number
  response_samples: number
  response_sum_ms: number
  cache_samples: number
  cache_full: Amount
  cache_read: Amount
  cache_write: Amount
}

export interface Day extends Totals {
  day: string
  complete: boolean
  history_gap: boolean
}

export interface CostChange {
  delta: string
  volume: Amount
  per_request: Amount
}

export interface Contribution {
  id: string | null
  label: string | null
  project?: string
  department?: string
  other: boolean
  current: Totals
  previous: Totals
  change: CostChange | null
}

export interface DailyReport extends DayQuery {
  from: string
  until: string
  generated_at: string
  scope: CostScope
  currency: 'USD'
  group_by: Dimension
  allocation_change: { quota: Amount; gift: Amount; recharge: Amount; overdraft: Amount } | null
  groups: Contribution[]
  series: Day[]
  change: CostChange | null
  latency_p95_ms: number | null
  first_byte_p95_ms: number | null
  budget: {
    limit: Amount
    spent: Amount
    complete: boolean
    remaining_days: number
    remaining: Amount
    daily_allowance: Amount
    forecast: Amount
    projected_excess: Amount
    sample_days: number
  }
}

export interface Channel {
  day: string
  provider_id: string | null
  label: string | null
  attempts: number
  attempt_success: number
  attempts_failed: number
  first_attempts: number
  first_success: number
  retried: number
  recovered: number
  final_success: number
  final_failed: number
  cancelled: number
  missing_trace: number
  latency_samples: number
  latency_p95_ms: number | null
  first_byte_samples: number
  first_byte_p95_ms: number | null
  upstream_cost: Amount
  cost_samples: number
  final_requests: number
  rate_limited: number
  upstream_errors: number
}

export interface Recovery {
  from_id: string | null
  from_name: string | null
  to_id: string | null
  to_name: string | null
  requests: number
}

export interface ChannelReport extends DayQuery {
  recoveries: Recovery[]
  generated_at: string
  series: Channel[]
  providers: Channel[]
  gaps: string[]
}
export interface Assignment {
  api_key_id: string
  project: string | null
  department: string | null
}

const base = (scope: CostScope) => scope === 'personal' ? '/api/users/me/usage' : '/api/admin/overview'

export const dailyInsightsApi = {
  async daily(scope: CostScope, day: DayQuery, group: Dimension, signal?: AbortSignal) {
    return (await apiClient.get<DailyReport>(`${base(scope)}/daily`, {
      params: { date: day.date, timezone: day.timezone, group_by: group }, signal, timeout: 25000,
    })).data
  },
  async channels(day: DayQuery, signal?: AbortSignal) {
    return (await apiClient.get<ChannelReport>('/api/admin/overview/channels', {
      params: { date: day.date, timezone: day.timezone }, signal, timeout: 25000,
    })).data
  },
  async setBudget(scope: CostScope, month: string, amount: Amount) {
    await apiClient.put(`${base(scope)}/monthly-budget`, { month, amount })
  },
  async assign(assignment: Assignment) {
    await apiClient.put('/api/admin/overview/key-assignment', assignment)
  },
}

export interface RoutingFailoverRule {
  pattern: string
  status_codes: number[]
}

export interface RoutingFailoverRules {
  success_failover_patterns: RoutingFailoverRule[]
  error_stop_patterns: RoutingFailoverRule[]
}

export interface RoutingFailoverPolicy {
  max_transfer_count: number
  max_transfer_timeout_seconds: number
  failover_rules: RoutingFailoverRules
}

export type RoutingPriorityMode = 'provider' | 'global_key'
export type RoutingSchedulingMode = 'fixed_order' | 'cache_affinity' | 'load_balance'
export type RoutingRulePhase = 'client_request' | 'provider_request'
export type RoutingSortingScope = 'unified' | 'per_model'

export interface RoutingDefaultPolicy extends RoutingFailoverPolicy {
  priority_mode: RoutingPriorityMode
  scheduling_mode: RoutingSchedulingMode
  keep_priority_on_conversion: boolean
  strict_format_conversion: boolean
  enable_cf_heartbeat: boolean
  cyber_continue_failover: boolean
  cancel_on_client_disconnect: boolean
  /** 首个候选的总尝试次数；后续候选始终只尝试 1 次。0 或 1 表示不重试 */
  sticky_key_attempts: number
}

export interface RoutingPoolSchedulingPreset {
  preset: string
  enabled: boolean
  mode?: string | null
}

export interface RoutingPoolPolicyOverride {
  scheduling_presets: RoutingPoolSchedulingPreset[]
}

export interface RoutingModelPolicy {
  model: string
  allowed_providers: string[]
  allowed_keys: string[]
  provider_enabled_overrides: Record<string, boolean>
  provider_priority_overrides: Record<string, number>
  key_priority_overrides: Record<string, number>
  /** api_format -> key_id -> priority；同一 Key 在不同 API 格式下可独立排序 */
  key_priority_overrides_by_format: Record<string, Record<string, number>>
  pool_priority_overrides: Record<string, number>
  pool_policy_overrides: Record<string, RoutingPoolPolicyOverride>
}

export interface RoutingRule {
  id: string
  priority: number
  enabled: boolean
  phase: RoutingRulePhase
  conditions: unknown
  actions: unknown[]
  stop_processing: boolean
}

export interface RoutingPredicateCondition {
  field: string
  op: 'eq' | 'prefix'
  value: string
}

export interface RoutingSetSchedulingAction {
  type: 'set_scheduling'
  priority_mode: RoutingPriorityMode
  scheduling_mode: RoutingSchedulingMode
  sticky_key_attempts?: number
}

export interface RoutingGroupConfig {
  billing_multiplier: number
  user_visible: boolean
  disabled_providers: string[]
  default_policy: RoutingDefaultPolicy
  model_policies: RoutingModelPolicy[]
  rules: RoutingRule[]
}

export interface RoutingCandidateRankVector {
  provider_priority_before: number
  provider_priority_after: number
  key_priority_before: number
  key_priority_after: number
}

export interface RoutingCandidateTrace {
  candidate_kind: 'provider' | 'pool_group'
  provider_id: string
  endpoint_id: string
  model_id: string
  key_id?: string | null
  ranking_vector: RoutingCandidateRankVector
  skip_reason?: string | null
  selected_order?: number | null
}

export interface RoutingDecisionTrace {
  group_id?: string | null
  group_name?: string | null
  group_version?: number | null
  billing_multiplier?: number | null
  selection_source: string
  selected_rules: string[]
  original_model: string
  resolved_model: string
  client_api_format: string
  global_candidates: RoutingCandidateTrace[]
  pool_expansion: unknown[]
  runtime_facts: Record<string, unknown>
}

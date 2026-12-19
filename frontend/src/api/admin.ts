import type { PaginatedResponse } from './pagination'
import apiClient from './client'
import type { ModelTestCapabilities } from './endpoints/types'
import axios, { type AxiosRequestConfig } from 'axios'
import { cache, cachedRequest, buildCacheKey } from '@/utils/cache'
import type { BillingSummary } from './auth'
import type { ApiKeyInstallSession, InstallSessionTargetSystem, InstallTargetCli } from './me'

const SYSTEM_DATA_IMPORT_TIMEOUT_MS = 10 * 60 * 1000
const ALL_SYSTEM_CONFIGS_CACHE_KEY = 'admin:system:configs'

export interface AdminTimeSeriesPoint extends Record<string, unknown> {
  date: string
  total_cost: number
}

export interface AdminSystemConfigItem {
  key: string
  value: unknown
  description?: string
  is_set?: boolean
}

export interface SmtpSettings {
  smtp_host: string
  smtp_port: number
  smtp_user: string | null
  smtp_password?: string
  clear_password?: boolean
  smtp_use_tls: boolean
  smtp_use_ssl: boolean
  smtp_from_email: string
  smtp_from_name: string
}

export interface SystemDataImportOptions {
  onUploadProgress?: AxiosRequestConfig['onUploadProgress']
}

function extractConflictPayload(error: unknown): ManualUsageCleanupConflict | null {
  if (!axios.isAxiosError(error) || error.response?.status !== 409) {
    return null
  }
  const data = error.response.data as ManualUsageCleanupConflict | undefined
  if (!data || data.detail !== 'usage_cleanup_already_running') {
    return null
  }
  return data
}

// LDAP 配置导出结构
export interface LDAPConfigExport {
  server_url: string
  bind_dn: string
  bind_password?: string
  base_dn: string
  user_search_filter?: string
  username_attr?: string
  email_attr?: string
  display_name_attr?: string
  is_enabled?: boolean
  is_exclusive?: boolean
  use_starttls?: boolean
  connect_timeout?: number
}

// OAuth Provider 导出结构
export interface OAuthProviderExport {
  provider_type: string
  display_name: string
  client_id: string
  client_secret?: string
  authorization_url_override?: string | null
  token_url_override?: string | null
  userinfo_url_override?: string | null
  scopes?: string[] | null
  redirect_uri: string
  frontend_callback_url: string
  attribute_mapping?: Record<string, unknown>
  extra_config?: Record<string, unknown>
  is_enabled?: boolean
}

export interface SystemConfigExport {
  key: string
  value: unknown
  description?: string | null
}

// 配置导出数据结构
export interface ConfigExportData {
  version: string
  exported_at: string
  global_models: GlobalModelExport[]
  providers: ProviderExport[]
  proxy_nodes?: ProxyNodeExport[]
  ldap_config?: LDAPConfigExport | null
  oauth_providers?: OAuthProviderExport[]
  system_configs?: SystemConfigExport[]
}

export interface ProxyNodeExport {
  id: string
  name: string
  ip: string
  port: number
  region?: string | null
  is_manual: boolean
  proxy_url?: string | null
  proxy_username?: string | null
  proxy_password?: string | null
  tunnel_mode: boolean
  heartbeat_interval: number
  remote_config?: Record<string, unknown> | null
  config_version: number
}

// 用户导出数据结构
export interface UsersExportData {
  version: string
  exported_at: string
  user_groups?: UserGroupExport[]
  users: UserExport[]
  standalone_keys?: StandaloneKeyExport[]
  usage_aggregates?: UsageAggregateSnapshot
}

export interface AggregateExportData {
  version: string
  exported_at: string
  config_data: ConfigExportData
  user_data: UsersExportData
}

export type S3BackupScope = 'config' | 'users' | 'data'

export interface S3BackupRunResponse {
  message: string
  task: {
    id: string
    task_key: string
    status: string
    progress_message?: string
  }
}

export interface UserGroupExport {
  id?: string
  name: string
  description?: string | null
  allowed_providers?: string[] | null
  allowed_providers_mode?: 'inherit' | 'unrestricted' | 'specific' | 'deny_all'
  allowed_api_formats?: string[] | null
  allowed_api_formats_mode?: 'inherit' | 'unrestricted' | 'specific' | 'deny_all'
  allowed_models?: string[] | null
  allowed_models_mode?: 'inherit' | 'unrestricted' | 'specific' | 'deny_all'
  rate_limit?: number | null
  rate_limit_mode?: 'inherit' | 'system' | 'custom'
}

export interface UserExport {
  id?: string
  email: string
  email_verified?: boolean
  username: string
  password_hash?: string | null
  role: string
  allowed_providers?: string[] | null
  allowed_providers_mode?: 'inherit' | 'unrestricted' | 'specific' | 'deny_all'
  allowed_api_formats?: string[] | null
  allowed_api_formats_mode?: 'inherit' | 'unrestricted' | 'specific' | 'deny_all'
  allowed_models?: string[] | null
  allowed_models_mode?: 'inherit' | 'unrestricted' | 'specific' | 'deny_all'
  rate_limit?: number | null  // null = 跟随系统默认，0 = 不限制
  rate_limit_mode?: 'inherit' | 'system' | 'custom'
  model_capability_settings?: Record<string, Record<string, boolean>>
  feature_settings?: Record<string, unknown> | null
  group_ids?: string[]
  group_names?: string[]
  unlimited?: boolean
  wallet?: BillingSummary | null
  is_active: boolean
  request_count?: number
  total_tokens?: number
  api_keys: UserApiKeyExport[]
}

export interface UserApiKeyExport {
  api_key_id?: string
  // Legacy 1.3-1.5 import-only credential fields. Version 1.6 exports omit them.
  key?: string | null
  key_hash?: string | null
  key_encrypted?: string | null
  credential_state?: 'not_exported'
  name?: string | null
  is_standalone: boolean
  allowed_providers?: string[] | null
  allowed_api_formats?: string[] | null
  allowed_models?: string[] | null
  ip_rules?: string[] | null
  rate_limit?: number | null  // legacy/null 兼容；1.3+ standalone null = 跟随系统默认
  concurrent_limit?: number | null
  force_capabilities?: Record<string, boolean>
  feature_settings?: Record<string, unknown> | null
  is_active: boolean
  expires_at?: string | null
  auto_delete_on_expiry?: boolean
  total_requests?: number
  total_tokens?: number
  total_cost_usd?: number
}

// 独立余额 Key 导出结构（与 UserApiKeyExport 相同，但不包含 is_standalone）
export type StandaloneKeyExport = Omit<UserApiKeyExport, 'is_standalone'>

export interface StatsDailyAggregateExport {
  date_unix_secs: number
  total_requests: number
  success_requests: number
  error_requests: number
  input_tokens: number
  output_tokens: number
  cache_creation_tokens: number
  cache_read_tokens: number
  total_cost: number
  actual_total_cost: number
  is_complete: boolean
  aggregated_at_unix_secs?: number | null
}

export interface StatsUserDailyAggregateExport {
  user_id: string
  username?: string | null
  date_unix_secs: number
  total_requests: number
  success_requests: number
  error_requests: number
  input_tokens: number
  output_tokens: number
  cache_creation_tokens: number
  cache_read_tokens: number
  total_cost: number
}

export interface StatsDailyApiKeyAggregateExport {
  api_key_id: string
  api_key_name?: string | null
  date_unix_secs: number
  total_requests: number
  success_requests: number
  error_requests: number
  input_tokens: number
  output_tokens: number
  cache_creation_tokens: number
  cache_read_tokens: number
  total_cost: number
}

export interface UsageAggregateSnapshot {
  stats_daily?: StatsDailyAggregateExport[]
  stats_user_daily?: StatsUserDailyAggregateExport[]
  stats_daily_api_key?: StatsDailyApiKeyAggregateExport[]
}

export interface UsageAggregateImportCounter {
  created: number
  updated: number
  skipped: number
}

export interface UsageAggregateImportSummary {
  stats_daily: UsageAggregateImportCounter
  stats_user_daily: UsageAggregateImportCounter
  stats_daily_api_key: UsageAggregateImportCounter
  skipped_unmapped_user_daily: number
  skipped_unmapped_api_key_daily: number
}

export interface GlobalModelExport {
  name: string
  display_name: string
  usage_count?: number | null
  default_price_per_request?: number | null
  default_tiered_pricing: Record<string, unknown>
  supported_capabilities?: string[] | null
  config?: Record<string, unknown>
  is_active: boolean
}

export interface ProviderExport {
  name: string
  description?: string | null
  website?: string | null
  provider_type?: string
  billing_type?: string | null
  monthly_quota_usd?: number | null
  quota_reset_day?: number
  provider_priority?: number
  keep_priority_on_conversion?: boolean
  enable_format_conversion?: boolean
  is_active: boolean
  concurrent_limit?: number | null
  max_retries?: number | null
  stream_first_byte_timeout?: number | null
  request_timeout?: number | null
  proxy?: Record<string, unknown>
  config?: Record<string, unknown>
  endpoints: EndpointExport[]
  api_keys: ProviderKeyExport[]
  models: ModelExport[]
}

export interface EndpointExport {
  api_format: string
  base_url: string
  header_rules?: Record<string, unknown>[] | null
  body_rules?: Record<string, unknown>[] | null
  max_retries?: number
  is_active: boolean
  custom_path?: string | null
  config?: Record<string, unknown>
  format_acceptance_config?: Record<string, unknown> | null
  proxy?: Record<string, unknown>
}

export interface ProviderKeyExport {
  api_key: string
  auth_type?: string
  auth_config?: string | Record<string, unknown> | null
  name?: string | null
  note?: string | null
  api_formats: string[]
  supported_endpoints?: string[]
  rate_multipliers?: Record<string, number> | null
  internal_priority?: number
  global_priority_by_format?: Record<string, number> | null
  auth_type_by_format?: Record<string, 'api_key' | 'bearer'> | null
  allow_auth_channel_mismatch_formats?: string[] | null
  rpm_limit?: number | null
  allowed_models?: string[] | null
  capabilities?: Record<string, boolean>
  cache_ttl_minutes?: number
  max_probe_interval_minutes?: number
  auto_fetch_models?: boolean
  locked_models?: string[] | null
  model_include_patterns?: string[] | null
  model_exclude_patterns?: string[] | null
  is_active: boolean
  proxy?: Record<string, unknown> | null
  fingerprint?: Record<string, unknown> | null
}

export interface ModelExport {
  global_model_name: string | null
  provider_model_name: string
  provider_model_mappings?: Record<string, unknown>
  price_per_request?: number | null
  tiered_pricing?: Record<string, unknown>
  supports_vision?: boolean | null
  supports_function_calling?: boolean | null
  supports_streaming?: boolean | null
  supports_extended_thinking?: boolean | null
  supports_image_generation?: boolean | null
  supports_embedding?: boolean | null
  is_active: boolean
  config?: Record<string, unknown>
}

// 邮件模板接口
export interface EmailTemplateInfo {
  type: string
  name: string
  variables: string[]
  subject: string
  html: string
  is_custom: boolean
  default_subject?: string
  default_html?: string
}

export interface EmailTemplatesResponse {
  templates: EmailTemplateInfo[]
}

export interface EmailTemplatePreviewResponse {
  html: string
  variables: Record<string, string>
}

export interface EmailTemplateResetResponse {
  message: string
  template: {
    type: string
    name: string
    subject: string
    html: string
  }
}

export interface CleanupRunRecord {
  id: string
  kind: string
  trigger: string
  status: 'processing' | 'completed' | 'failed'
  message: string
  started_at_unix_secs: number
  completed_at_unix_secs: number | null
  duration_ms: number | null
  summary: Record<string, unknown>
  error: string | null
}

export interface CleanupRunListResponse {
  items: CleanupRunRecord[]
}

export interface CleanupTaskResponse {
  message: string
  task: CleanupRunRecord
}

export interface ManualUsageCleanupSummary {
  body_externalized: number
  legacy_body_refs_migrated: number
  body_cleaned: number
  header_cleaned: number
  keys_cleaned: number
  records_deleted: number
}

export type ManualUsageCleanupMode = 'policy' | 'older_than_days' | 'before_now'
export type ManualUsageCleanupTarget = 'detail_body' | 'compressed_body' | 'headers' | 'records'

export interface ManualUsageCleanupTargets {
  detail_body: boolean
  compressed_body: boolean
  headers: boolean
  records: boolean
  expired_keys: boolean
}

export interface ManualUsageCleanupRequest {
  mode?: ManualUsageCleanupMode
  older_than_days?: number
  targets?: ManualUsageCleanupTarget[]
}

export interface ManualUsageCleanupTaskResponse {
  message: string
  mode: ManualUsageCleanupMode
  requested_older_than_days: number | null
  targets: ManualUsageCleanupTargets
  task: CleanupRunRecord
}

export interface ManualUsageCleanupPreview {
  mode: ManualUsageCleanupMode
  requested_older_than_days: number | null
  targets: ManualUsageCleanupTargets
  effective_cutoffs: {
    detail: string
    compressed: string
    header: string
    log: string
  }
  counts: {
    detail: number
    compressed: number
    header: number
    log: number
  }
}

export interface ManualUsageCleanupConflict {
  detail: 'usage_cleanup_already_running'
  message: string
}

// 检查更新响应
export interface CheckUpdateResponse {
  current_version: string
  latest_version: string | null
  has_update: boolean
  updatable: boolean
  update_blocker: string | null
  release_url: string | null
  release_notes: string | null
  published_at: string | null
  error: string | null
}

export interface SystemUpdateCapabilityResponse {
  supported: boolean
  build_type: string
  update_strategy?: 'self' | 'docker' | 'manual' | string
  strategy?: 'self' | 'docker' | 'manual' | string
  deployment_topology?: 'single-node' | 'multi-node' | string
  topology?: 'single-node' | 'multi-node' | string
  enabled: boolean
  rollback_available: boolean
  task_status: string
  task_error: string | null
  install_root?: string
  base_dir?: string
  data_dir?: string
  logs_dir?: string
  docker_update_command?: string | null
  message: string
}

export interface UpdateTaskStatusResponse {
  phase: string
  error: string | null
  output: string | null
  progress_label?: string | null
  downloaded_bytes?: number | null
  total_bytes?: number | null
  progress_percent?: number | null
}

export interface UpdateHistoryEntry {
  timestamp: string
  operation: string
  success: boolean
  error: string | null
  output_tail: string | null
}

export interface UpdateHistoryResponse {
  entries: UpdateHistoryEntry[]
}

export interface ApplySystemUpdateResponse {
  message: string
  started: boolean
  need_restart: boolean
}

export interface ReleaseEntry {
  version: string
  release_url: string | null
  release_notes: string | null
  published_at: string | null
  tarball_url?: string | null
  sha256sums_url?: string | null
  is_current: boolean
  is_newer: boolean
  updatable: boolean
  update_blocker: string | null
}

export interface ReleasesListResponse {
  current_version: string
  releases: ReleaseEntry[]
  error: string | null
}

// LDAP 配置响应
export interface LdapConfigResponse {
  server_url: string | null
  bind_dn: string | null
  base_dn: string | null
  has_bind_password: boolean
  user_search_filter: string
  username_attr: string
  email_attr: string
  display_name_attr: string
  is_enabled: boolean
  is_exclusive: boolean
  use_starttls: boolean
  connect_timeout: number
}

// LDAP 配置更新请求
export interface LdapConfigUpdateRequest {
  server_url: string
  bind_dn: string
  bind_password?: string
  base_dn: string
  user_search_filter?: string
  username_attr?: string
  email_attr?: string
  display_name_attr?: string
  is_enabled?: boolean
  is_exclusive?: boolean
  use_starttls?: boolean
  connect_timeout?: number
}

// LDAP 连接测试响应
export interface LdapTestResponse {
  success: boolean
  message: string
}

// Provider 模型查询响应
export interface ProviderModelsQueryResponse {
  success: boolean
  data: {
    models: Array<{
      id: string
      object?: string
      created?: number
      owned_by?: string
      display_name?: string
      api_format?: string
      api_formats?: string[]
      model_test_capabilities?: ModelTestCapabilities | null
    }>
    error?: string
    warning?: string
    from_cache?: boolean
  }
  provider: {
    id: string
    name: string
    display_name: string
  }
}

export interface ConfigImportRequest extends ConfigExportData {
  merge_mode: 'skip' | 'overwrite' | 'error'
}

export interface UsersImportRequest extends UsersExportData {
  merge_mode: 'skip' | 'overwrite' | 'error'
}

export interface UsersImportResponse {
  message: string
  stats: {
    user_groups?: { created: number; updated: number; skipped: number }
    users: { created: number; updated: number; skipped: number }
    api_keys: { created: number; updated?: number; skipped: number }
    standalone_keys?: { created: number; updated?: number; skipped: number }
    usage_aggregates?: UsageAggregateImportSummary
    errors: string[]
  }
}

export interface AggregateImportRequest extends AggregateExportData {
  merge_mode: 'skip' | 'overwrite' | 'error'
}

export interface AggregateImportResponse {
  message: string
  config: ConfigImportResponse
  users: UsersImportResponse
}

export interface ConfigImportResponse {
  message: string
  stats: {
    global_models: { created: number; updated: number; skipped: number }
    proxy_nodes?: { created: number; updated: number; skipped: number }
    providers: { created: number; updated: number; skipped: number }
    endpoints: { created: number; updated: number; skipped: number }
    keys: { created: number; updated: number; skipped: number }
    models: { created: number; updated: number; skipped: number }
    ldap?: { created: number; updated: number; skipped: number }
    oauth?: { created: number; updated: number; skipped: number }
    system_configs?: { created: number; updated: number; skipped: number }
    errors: string[]
  }
}

// API密钥管理相关接口定义
export interface AdminApiKey {
  id: string // UUID
  user_id: string // UUID
  user_email?: string
  username?: string
  name?: string
  key_display?: string  // 脱敏后的密钥显示
  is_active: boolean
  is_standalone: boolean  // 是否为独立余额Key
  total_requests?: number
  total_tokens?: number | null
  total_cost_usd?: number
  rate_limit?: number | null  // null = 跟随系统默认，0 = 不限制
  concurrent_limit?: number | null  // null = 跟随系统默认，0 = 不限制
  allowed_providers?: string[] | null  // 允许的提供商列表
  allowed_api_formats?: string[] | null  // 允许的 API 格式列表
  allowed_models?: string[] | null  // 允许的模型列表
  ip_rules?: string[] | null  // IP 限制规则
  feature_settings?: Record<string, unknown> | null
  auto_delete_on_expiry?: boolean  // 过期后是否自动删除
  last_used_at?: string
  expires_at?: string
  created_at: string
  updated_at?: string
  wallet?: BillingSummary | null
}

export interface CreateStandaloneApiKeyRequest {
  name?: string
  allowed_providers?: string[] | null
  allowed_api_formats?: string[] | null
  allowed_models?: string[] | null
  ip_rules?: string[] | null
  rate_limit?: number | null  // null = 跟随系统默认，0 = 不限制
  concurrent_limit?: number | null  // null = 跟随系统默认，0 = 不限制
  expires_at?: string | null  // RFC3339 时间，null = 永不过期
  initial_balance_usd: number | null  // 初始余额，null = 无限制
  unlimited_balance?: boolean | null  // 编辑时仅切换额度模式，不调整余额数值
  auto_delete_on_expiry?: boolean  // 过期后是否自动删除
  feature_settings?: Record<string, unknown> | null
}

export interface AdminApiKeysResponse extends PaginatedResponse {
  api_keys: AdminApiKey[]
  total: number
  limit: number
  skip: number
}

export interface LeaderboardItem {
  rank: number
  id: string
  name: string
  value: number
  requests: number
  tokens: number
  cost: number
  member_count?: number
  active_member_count?: number
}

export interface LeaderboardResponse {
  items: LeaderboardItem[]
  total: number
  metric: string
  start_date?: string | null
  end_date?: string | null
  attribution?: 'current_membership'
}

export interface CostForecastResponse {
  history: Array<{ date: string; total_cost: number }>
  forecast: Array<{ date: string; total_cost: number }>
  slope: number
  intercept: number
  start_date: string
  end_date: string
}

export interface CostSavingsResponse {
  cache_read_tokens: number
  cache_read_cost: number
  cache_creation_cost: number
  estimated_full_cost: number
  cache_savings: number
}

export interface QuotaUsageProvider {
  id: string
  name: string
  quota_usd: number
  used_usd: number
  remaining_usd: number
  usage_percent: number
  quota_expires_at?: string | null
  estimated_exhaust_at?: string | null
}

export interface QuotaUsageResponse {
  providers: QuotaUsageProvider[]
}

export interface AdminAnalyticsRequestOptions {
  skipCache?: boolean
}

export interface PercentileItem {
  date: string
  p50_response_time_ms?: number | null
  p90_response_time_ms?: number | null
  p99_response_time_ms?: number | null
  p50_first_byte_time_ms?: number | null
  p90_first_byte_time_ms?: number | null
  p99_first_byte_time_ms?: number | null
}

export interface ProviderPerformanceSummary {
  request_count: number
  success_rate: number
  avg_output_tps: number | null
  avg_first_byte_time_ms: number | null
  avg_response_time_ms: number | null
  p90_response_time_ms?: number | null
  p99_response_time_ms?: number | null
  p90_first_byte_time_ms?: number | null
  p99_first_byte_time_ms?: number | null
  tps_sample_count?: number
  response_time_sample_count?: number
  first_byte_sample_count?: number
  slow_request_count?: number
}

export interface ProviderPerformanceItem {
  provider_id: string
  provider: string
  request_count: number
  success_count: number
  error_count: number
  success_rate: number
  output_tokens: number
  avg_output_tps: number | null
  avg_first_byte_time_ms: number | null
  avg_response_time_ms: number | null
  p90_response_time_ms: number | null
  p99_response_time_ms?: number | null
  p90_first_byte_time_ms: number | null
  p99_first_byte_time_ms?: number | null
  tps_sample_count: number
  response_time_sample_count?: number
  first_byte_sample_count: number
  slow_request_count?: number
}

export interface ProviderPerformanceTimelineItem {
  date: string
  provider_id: string
  provider: string
  request_count: number
  output_tokens: number
  avg_output_tps: number | null
  avg_first_byte_time_ms: number | null
  avg_response_time_ms: number | null
  success_rate: number
  slow_request_count?: number
}

export interface ProviderPerformanceResponse {
  summary: ProviderPerformanceSummary
  providers: ProviderPerformanceItem[]
  timeline: ProviderPerformanceTimelineItem[]
}

export interface ErrorDistributionItem {
  category: string
  count: number
}

export interface ErrorTrendItem {
  date: string
  total: number
  categories: Record<string, number>
}

export interface ErrorDistributionResponse {
  distribution: ErrorDistributionItem[]
  trend: ErrorTrendItem[]
}

export interface ComparisonMetric {
  total_requests: number
  total_tokens: number
  total_cost: number
  actual_total_cost: number
  avg_response_time_ms: number
  error_requests: number
}

export interface ComparisonResponse {
  current: ComparisonMetric
  comparison: ComparisonMetric
  change_percent: Record<string, number | null>
  current_start: string
  current_end: string
  comparison_start: string
  comparison_end: string
}


export interface ApiKeyToggleResponse {
  id: string // UUID
  is_active: boolean
  message: string
}

export interface ApiKeyLockResponse {
  id: string // UUID
  is_locked: boolean
  message: string
}

async function purge<T>(target: string): Promise<T> {
  const response = await apiClient.post<T>(`/api/admin/system/purge/${target}`)
  return response.data
}

// 管理员API密钥管理相关API
export const adminApi = {
  // 获取所有独立余额Keys列表
  async getAllApiKeys(params?: {
    skip?: number
    limit?: number
    is_active?: boolean
    include_usage_summary?: boolean
  }): Promise<AdminApiKeysResponse> {
    const response = await apiClient.get<AdminApiKeysResponse>('/api/admin/api-keys', {
      params
    })
    return response.data
  },

  // 创建独立余额Key
  async createStandaloneApiKey(data: CreateStandaloneApiKeyRequest): Promise<AdminApiKey & { key: string }> {
    const response = await apiClient.post<AdminApiKey & { key: string }>(
      '/api/admin/api-keys',
      data
    )
    return response.data
  },

  // 更新独立余额Key
  async updateApiKey(
    keyId: string,
    data: Partial<CreateStandaloneApiKeyRequest>
  ): Promise<AdminApiKey & { message: string }> {
    const response = await apiClient.put<AdminApiKey & { message: string }>(
      `/api/admin/api-keys/${keyId}`,
      data
    )
    return response.data
  },

  // 切换API密钥状态（启用/禁用）
  async toggleApiKey(keyId: string): Promise<ApiKeyToggleResponse> {
    const response = await apiClient.patch<ApiKeyToggleResponse>(
      `/api/admin/api-keys/${keyId}`
    )
    return response.data
  },

  // 删除API密钥
  async deleteApiKey(keyId: string): Promise<{ message: string }> {
    const response = await apiClient.delete<{ message: string}>(
      `/api/admin/api-keys/${keyId}`
    )
    return response.data
  },

  // 切换用户普通 API Key 锁定状态（锁定/解锁）
  async toggleUserApiKeyLock(userId: string, keyId: string): Promise<ApiKeyLockResponse> {
    const response = await apiClient.patch<ApiKeyLockResponse>(
      `/api/admin/users/${userId}/api-keys/${keyId}/lock`
    )
    return response.data
  },

  // 获取API密钥详情（可选包含完整密钥）
  async getApiKeyDetail(keyId: string, includeKey: boolean = false): Promise<AdminApiKey & { key?: string }> {
    const response = await apiClient.get<AdminApiKey & { key?: string }>(
      `/api/admin/api-keys/${keyId}`,
      { params: { include_key: includeKey } }
    )
    return response.data
  },

  // 获取完整的API密钥（用于复制）- 便捷方法
  async getFullApiKey(keyId: string): Promise<{ key: string }> {
    const response = await apiClient.get<{ key: string }>(
      `/api/admin/api-keys/${keyId}`,
      { params: { include_key: true } }
    )
    return response.data
  },

  // 创建独立余额 Key 的 CLI 安装会话
  async createApiKeyInstallSession(
    keyId: string,
    data: { target_cli: InstallTargetCli; target_system: InstallSessionTargetSystem }
  ): Promise<ApiKeyInstallSession> {
    const response = await apiClient.post<ApiKeyInstallSession>(
      `/api/admin/api-keys/${keyId}/install-sessions`,
      data
    )
    return response.data
  },

  // 系统配置相关
  // 获取所有系统配置
  async getAllSystemConfigs(
    options: { cacheTtlMs?: number } = {},
  ): Promise<AdminSystemConfigItem[]> {
    return cachedRequest(
      ALL_SYSTEM_CONFIGS_CACHE_KEY,
      async () => {
        const response = await apiClient.get<AdminSystemConfigItem[]>('/api/admin/system/configs')
        return response.data
      },
      options.cacheTtlMs ?? 0,
    )
  },

  // 获取特定系统配置
  async getSystemConfig(
    key: string,
    options: { cacheTtlMs?: number } = {},
  ): Promise<{ key: string; value: unknown; is_set?: boolean }> {
    const cacheTtlMs = options.cacheTtlMs ?? 0
    const cacheKey = buildCacheKey('admin:system:config', { key })
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<{ key: string; value: unknown; is_set?: boolean }>(
          `/api/admin/system/configs/${key}`
        )
        return response.data
      },
      cacheTtlMs,
    )
  },

  // 更新系统配置
  async updateReferralSettings(payload: {
    referral_enabled?: boolean
    referral_reward_mode?: string
    referral_recharge_percent?: number
    referral_headcount_amount_usd?: number
    referral_headcount_trigger?: string
    require_email_verification?: boolean
  }): Promise<void> {
    await apiClient.put('/api/admin/system/referral-settings', payload)
    cache.delete(ALL_SYSTEM_CONFIGS_CACHE_KEY)
    for (const key of Object.keys(payload)) cache.delete(buildCacheKey('admin:system:config', { key }))
  },

  async updateSystemConfig(
    key: string,
    value: unknown,
    description?: string,
    requestConfig?: Parameters<typeof apiClient.put>[2],
  ): Promise<{ key: string; value: unknown; description?: string }> {
    const response = await apiClient.put<{ key: string; value: unknown; description?: string }>(
      `/api/admin/system/configs/${key}`,
      { value, description },
      requestConfig,
    )
    cache.delete(ALL_SYSTEM_CONFIGS_CACHE_KEY)
    cache.delete(buildCacheKey('admin:system:config', { key }))
    return response.data
  },

  // 删除系统配置
  async deleteSystemConfig(key: string): Promise<{ message: string }> {
    const response = await apiClient.delete<{ message: string }>(
      `/api/admin/system/configs/${key}`
    )
    cache.delete(ALL_SYSTEM_CONFIGS_CACHE_KEY)
    cache.delete(buildCacheKey('admin:system:config', { key }))
    return response.data
  },

  // 获取系统统计
  async getSystemStats(): Promise<Record<string, unknown>> {
    const response = await apiClient.get<Record<string, unknown>>('/api/admin/system/stats')
    return response.data
  },

  // 获取可用的API格式列表
  async getApiFormats(): Promise<{ formats: Array<{ value: string; label: string; default_path: string; aliases: string[] }> }> {
    const response = await apiClient.get<{ formats: Array<{ value: string; label: string; default_path: string; aliases: string[] }> }>(
      '/api/admin/system/api-formats'
    )
    return response.data
  },

  // 导出配置
  async exportConfig(): Promise<ConfigExportData> {
    const response = await apiClient.get<ConfigExportData>('/api/admin/system/config/export')
    return response.data
  },

  // 导入配置
  async importConfig(data: ConfigImportRequest, options: SystemDataImportOptions = {}): Promise<ConfigImportResponse> {
    const response = await apiClient.post<ConfigImportResponse>(
      '/api/admin/system/config/import',
      data,
      { timeout: SYSTEM_DATA_IMPORT_TIMEOUT_MS, ...options }
    )
    cache.clear()
    return response.data
  },

  // 导出用户数据
  async exportUsers(): Promise<UsersExportData> {
    const response = await apiClient.get<UsersExportData>('/api/admin/system/users/export')
    return response.data
  },

  // 导入用户数据
  async importUsers(data: UsersImportRequest, options: SystemDataImportOptions = {}): Promise<UsersImportResponse> {
    const response = await apiClient.post<UsersImportResponse>(
      '/api/admin/system/users/import',
      data,
      { timeout: SYSTEM_DATA_IMPORT_TIMEOUT_MS, ...options }
    )
    return response.data
  },

  // 导出完整备份（配置数据 + 用户数据）
  async exportAggregateData(): Promise<AggregateExportData> {
    const response = await apiClient.get<AggregateExportData>('/api/admin/system/data/export')
    return response.data
  },

  // 导入完整备份（配置数据 + 用户数据）
  async importAggregateData(data: AggregateImportRequest, options: SystemDataImportOptions = {}): Promise<AggregateImportResponse> {
    const response = await apiClient.post<AggregateImportResponse>(
      '/api/admin/system/data/import',
      data,
      { timeout: SYSTEM_DATA_IMPORT_TIMEOUT_MS, ...options }
    )
    cache.clear()
    return response.data
  },

  // 立即执行 S3 备份
  async runS3Backup(): Promise<S3BackupRunResponse> {
    const response = await apiClient.post<S3BackupRunResponse>(
      '/api/admin/system/backups/s3/run'
    )
    return response.data
  },

  // 查询 Provider 可用模型（从上游 API 获取）
  async queryProviderModels(providerId: string, apiKeyId?: string, forceRefresh = false): Promise<ProviderModelsQueryResponse> {
    const response = await apiClient.post<ProviderModelsQueryResponse>(
      '/api/admin/provider-query/models',
      { provider_id: providerId, api_key_id: apiKeyId, force_refresh: forceRefresh }
    )
    return response.data
  },

  async queryProviderModelsForKeys(providerId: string, apiKeyIds: string[], forceRefresh = false): Promise<ProviderModelsQueryResponse> {
    const response = await apiClient.post<ProviderModelsQueryResponse>(
      '/api/admin/provider-query/models',
      { provider_id: providerId, api_key_ids: apiKeyIds, force_refresh: forceRefresh }
    )
    return response.data
  },

  async saveSmtpSettings(settings: SmtpSettings) {
    const response = await apiClient.put<{ email_configured: boolean; password_is_set: boolean }>(
      '/api/admin/system/smtp', settings,
    )
    cache.delete(ALL_SYSTEM_CONFIGS_CACHE_KEY)
    for (const key of new Set([...Object.keys(settings), 'smtp_password'])) {
      if (key.startsWith('smtp_')) cache.delete(buildCacheKey('admin:system:config', { key }))
    }
    return response.data
  },

  // 测试 SMTP 连接，支持传入未保存的配置
  async testSmtpConnection(config: Record<string, unknown> = {}): Promise<{ success: boolean; message: string }> {
    const response = await apiClient.post<{ success: boolean; message: string }>(
      '/api/admin/system/smtp/test',
      config
    )
    return response.data
  },

  async testImportantNotification(options: 'all' | 'email' | 'server_chan' | 'bark' | {
    channel?: 'all' | 'email' | 'server_chan' | 'bark'
    item_key?: string
  } = 'all'): Promise<{
    success: boolean
    message: string
    channels: Array<{ channel: string; success: boolean; message: string }>
  }> {
    const payload = typeof options === 'string' ? { channel: options } : options
    const response = await apiClient.post<{
      success: boolean
      message: string
      channels: Array<{ channel: string; success: boolean; message: string }>
    }>('/api/admin/system/important-notification/test', payload)
    return response.data
  },

  // 邮件模板相关
  // 获取所有邮件模板
  async getEmailTemplates(): Promise<EmailTemplatesResponse> {
    const response = await apiClient.get<EmailTemplatesResponse>('/api/admin/system/email/templates')
    return response.data
  },

  // 获取指定类型的邮件模板
  async getEmailTemplate(templateType: string): Promise<EmailTemplateInfo> {
    const response = await apiClient.get<EmailTemplateInfo>(
      `/api/admin/system/email/templates/${templateType}`
    )
    return response.data
  },

  // 更新邮件模板
  async updateEmailTemplate(
    templateType: string,
    data: { subject?: string; html?: string }
  ): Promise<{ message: string }> {
    const response = await apiClient.put<{ message: string }>(
      `/api/admin/system/email/templates/${templateType}`,
      data
    )
    return response.data
  },

  // 预览邮件模板
  async previewEmailTemplate(
    templateType: string,
    data?: { html?: string } & Record<string, string>
  ): Promise<EmailTemplatePreviewResponse> {
    const response = await apiClient.post<EmailTemplatePreviewResponse>(
      `/api/admin/system/email/templates/${templateType}/preview`,
      data || {}
    )
    return response.data
  },

  // 重置邮件模板为默认值
  async resetEmailTemplate(templateType: string): Promise<EmailTemplateResetResponse> {
    const response = await apiClient.post<EmailTemplateResetResponse>(
      `/api/admin/system/email/templates/${templateType}/reset`
    )
    return response.data
  },

  // 获取系统版本信息
  async getSystemVersion(): Promise<{ version: string }> {
    const response = await apiClient.get<{ version: string }>(
      '/api/admin/system/version'
    )
    return response.data
  },

  // 检查系统更新
  async checkUpdate(force = false): Promise<CheckUpdateResponse> {
    const response = await apiClient.get<CheckUpdateResponse>(
      '/api/admin/system/check-update',
      force ? { params: { force: 'true' } } : undefined
    )
    return response.data
  },

  async getSystemReleases(force = false): Promise<ReleasesListResponse> {
    const response = await apiClient.get<ReleasesListResponse>(
      '/api/admin/system/releases',
      force ? { params: { force: 'true' } } : undefined
    )
    return response.data
  },

  // 获取一键更新能力
  async getSystemUpdateCapability(): Promise<SystemUpdateCapabilityResponse> {
    const response = await apiClient.get<SystemUpdateCapabilityResponse>(
      '/api/admin/system/update-capability'
    )
    return response.data
  },

  // 准备系统一键更新（下载并校验 release 包）
  async prepareSystemUpdate(version?: string | null): Promise<ApplySystemUpdateResponse> {
    const response = await apiClient.post<ApplySystemUpdateResponse>(
      '/api/admin/system/prepare-update',
      version ? { version } : undefined
    )
    return response.data
  },

  // 触发系统一键重启（切换 release 并退出等待进程管理器拉起）
  async applySystemUpdate(version?: string | null): Promise<ApplySystemUpdateResponse> {
    const response = await apiClient.post<ApplySystemUpdateResponse>(
      '/api/admin/system/apply-update',
      version ? { version } : undefined
    )
    return response.data
  },

  // 回滚到上一个版本
  async rollbackSystemUpdate(): Promise<ApplySystemUpdateResponse> {
    const response = await apiClient.post<ApplySystemUpdateResponse>(
      '/api/admin/system/rollback'
    )
    return response.data
  },

  // 查询更新任务状态
  async getUpdateStatus(): Promise<UpdateTaskStatusResponse> {
    const response = await apiClient.get<UpdateTaskStatusResponse>(
      '/api/admin/system/update-status'
    )
    return response.data
  },

  async getUpdateHistory(): Promise<UpdateHistoryResponse> {
    const response = await apiClient.get<UpdateHistoryResponse>(
      '/api/admin/system/update-history'
    )
    return response.data
  },

  // LDAP 配置相关
  // 获取 LDAP 配置
  async getLdapConfig(): Promise<LdapConfigResponse> {
    const response = await apiClient.get<LdapConfigResponse>('/api/admin/ldap/config')
    return response.data
  },

  // 更新 LDAP 配置
  async updateLdapConfig(config: LdapConfigUpdateRequest): Promise<{ message: string }> {
    const response = await apiClient.put<{ message: string }>(
      '/api/admin/ldap/config',
      config
    )
    return response.data
  },

  // 测试 LDAP 连接
  async testLdapConnection(config: LdapConfigUpdateRequest): Promise<LdapTestResponse> {
    const response = await apiClient.post<LdapTestResponse>('/api/admin/ldap/test', config)
    return response.data
  },

  // Stats / Leaderboards
  async getLeaderboardUsers(params?: {
    from?: string
    to?: string
    start_date?: string
    end_date?: string
    preset?: string
    timezone?: string
    tz_offset_minutes?: number
    metric?: 'requests' | 'tokens' | 'cost'
    order?: 'asc' | 'desc'
    limit?: number
    offset?: number
    provider_name?: string
    model?: string
    include_inactive?: boolean
    exclude_admin?: boolean
    user_group_id?: string
  }, options?: AdminAnalyticsRequestOptions): Promise<LeaderboardResponse> {
    const cacheKey = buildCacheKey('admin:stats:leaderboard:users', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<LeaderboardResponse>('/api/admin/stats/leaderboard/users', {
          params
        })
        return response.data
      },
      options?.skipCache ? 0 : 20 * 1000
    )
  },

  async getLeaderboardUserGroups(params?: {
    from?: string
    to?: string
    start_date?: string
    end_date?: string
    preset?: string
    timezone?: string
    tz_offset_minutes?: number
    metric?: 'requests' | 'tokens' | 'cost'
    order?: 'asc' | 'desc'
    limit?: number
    offset?: number
    provider_name?: string
    model?: string
    include_inactive?: boolean
    exclude_admin?: boolean
  }, options?: AdminAnalyticsRequestOptions): Promise<LeaderboardResponse> {
    const cacheKey = buildCacheKey('admin:stats:leaderboard:user-groups', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<LeaderboardResponse>(
          '/api/admin/stats/leaderboard/user-groups',
          { params }
        )
        return response.data
      },
      options?.skipCache ? 0 : 20 * 1000
    )
  },

  async getLeaderboardApiKeys(params?: {
    start_date?: string
    end_date?: string
    preset?: string
    timezone?: string
    tz_offset_minutes?: number
    metric?: 'requests' | 'tokens' | 'cost'
    order?: 'asc' | 'desc'
    limit?: number
    offset?: number
    provider_name?: string
    model?: string
    include_inactive?: boolean
    exclude_admin?: boolean
  }): Promise<LeaderboardResponse> {
    const cacheKey = buildCacheKey('admin:stats:leaderboard:api-keys', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<LeaderboardResponse>('/api/admin/stats/leaderboard/api-keys', {
          params
        })
        return response.data
      },
      20 * 1000
    )
  },

  async getLeaderboardModels(params?: {
    start_date?: string
    end_date?: string
    preset?: string
    timezone?: string
    tz_offset_minutes?: number
    metric?: 'requests' | 'tokens' | 'cost'
    order?: 'asc' | 'desc'
    limit?: number
    offset?: number
    provider_name?: string
    model?: string
  }): Promise<LeaderboardResponse> {
    const cacheKey = buildCacheKey('admin:stats:leaderboard:models', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<LeaderboardResponse>('/api/admin/stats/leaderboard/models', {
          params
        })
        return response.data
      },
      20 * 1000
    )
  },

  async getCostForecast(params?: {
    start_date?: string
    end_date?: string
    preset?: string
    timezone?: string
    tz_offset_minutes?: number
    days?: number
    forecast_days?: number
  }): Promise<CostForecastResponse> {
    const cacheKey = buildCacheKey('admin:stats:cost:forecast', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<CostForecastResponse>('/api/admin/stats/cost/forecast', {
          params
        })
        return response.data
      },
      30 * 1000
    )
  },

  async getCostSavings(params?: {
    start_date?: string
    end_date?: string
    preset?: string
    timezone?: string
    tz_offset_minutes?: number
    provider_name?: string
    model?: string
  }): Promise<CostSavingsResponse> {
    const cacheKey = buildCacheKey('admin:stats:cost:savings', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<CostSavingsResponse>('/api/admin/stats/cost/savings', {
          params
        })
        return response.data
      },
      30 * 1000
    )
  },

  async getQuotaUsage(): Promise<QuotaUsageResponse> {
    return cachedRequest(
      'admin:stats:providers:quota-usage',
      async () => {
        const response = await apiClient.get<QuotaUsageResponse>('/api/admin/stats/providers/quota-usage')
        return response.data
      },
      30 * 1000
    )
  },

  async getPercentiles(
    params?: {
      start_date?: string
      end_date?: string
      preset?: string
      timezone?: string
      tz_offset_minutes?: number
    },
    options?: AdminAnalyticsRequestOptions
  ): Promise<PercentileItem[]> {
    const cacheKey = buildCacheKey('admin:stats:performance:percentiles', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<PercentileItem[]>('/api/admin/stats/performance/percentiles', {
          params
        })
        return response.data
      },
      options?.skipCache ? 0 : 20 * 1000
    )
  },

  async getProviderPerformance(
    params?: {
      start_date?: string
      end_date?: string
      preset?: string
      timezone?: string
      tz_offset_minutes?: number
      granularity?: 'day' | 'hour'
      include_timeline?: boolean
      limit?: number
      provider_id?: string
      model?: string
      api_format?: string
      endpoint_kind?: string
      is_stream?: boolean
      has_format_conversion?: boolean
      slow_threshold_ms?: number
    },
    options?: AdminAnalyticsRequestOptions
  ): Promise<ProviderPerformanceResponse> {
    const cacheKey = buildCacheKey('admin:stats:performance:providers', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<ProviderPerformanceResponse>('/api/admin/stats/performance/providers', {
          params
        })
        return response.data
      },
      options?.skipCache ? 0 : 20 * 1000
    )
  },

  async getErrorDistribution(
    params?: {
      start_date?: string
      end_date?: string
      preset?: string
      timezone?: string
      tz_offset_minutes?: number
    },
    options?: AdminAnalyticsRequestOptions
  ): Promise<ErrorDistributionResponse> {
    const cacheKey = buildCacheKey('admin:stats:errors:distribution', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<ErrorDistributionResponse>('/api/admin/stats/errors/distribution', {
          params
        })
        return response.data
      },
      options?.skipCache ? 0 : 20 * 1000
    )
  },

  async getComparison(params: {
    current_start: string
    current_end: string
    comparison_type?: 'period' | 'year'
    timezone?: string
    tz_offset_minutes?: number
  }): Promise<ComparisonResponse> {
    const response = await apiClient.get<ComparisonResponse>('/api/admin/stats/comparison', {
      params
    })
    return response.data
  },

  // 数据清空
  purgeConfig: () => purge<CleanupTaskResponse>('config'),
  purgeUsers: () => purge<CleanupTaskResponse>('users'),
  async purgeUsage(): Promise<CleanupTaskResponse> {
    const response = await apiClient.post<CleanupTaskResponse>('/api/admin/system/purge/usage')
    return response.data
  },
  async purgeAuditLogs(): Promise<CleanupTaskResponse> {
    const response = await apiClient.post<CleanupTaskResponse>('/api/admin/system/purge/audit-logs')
    return response.data
  },
  purgeRequestBodies: () => purge<CleanupTaskResponse>('request-bodies'),
  async purgeRequestBodiesAsync(): Promise<CleanupTaskResponse> {
    const response = await apiClient.post<CleanupTaskResponse>('/api/admin/system/purge/request-bodies/task')
    return response.data
  },
  async purgeStats(): Promise<CleanupTaskResponse> {
    const response = await apiClient.post<CleanupTaskResponse>('/api/admin/system/purge/stats')
    return response.data
  },
  async getCleanupRuns(): Promise<CleanupRunListResponse> {
    const response = await apiClient.get<CleanupRunListResponse>('/api/admin/system/cleanup/runs')
    return response.data
  },

  async runManualUsageCleanup(
    params: ManualUsageCleanupRequest = {}
  ): Promise<ManualUsageCleanupTaskResponse | ManualUsageCleanupConflict> {
    const body: ManualUsageCleanupRequest = {}
    if (params.mode) {
      body.mode = params.mode
    }
    if (typeof params.older_than_days === 'number') {
      body.older_than_days = params.older_than_days
    }
    if (params.targets?.length) {
      body.targets = params.targets
    }
    try {
      const response = await apiClient.post<ManualUsageCleanupTaskResponse>(
        '/api/admin/system/cleanup/usage/manual',
        body
      )
      return response.data
    } catch (error) {
      const conflict = extractConflictPayload(error)
      if (conflict) {
        return conflict
      }
      throw error
    }
  },

  async previewManualUsageCleanup(
    params: ManualUsageCleanupRequest = {}
  ): Promise<ManualUsageCleanupPreview> {
    const query: Record<string, string | number> = {}
    if (params.mode) {
      query.mode = params.mode
    }
    if (typeof params.older_than_days === 'number') {
      query.older_than_days = params.older_than_days
    }
    if (params.targets?.length) {
      query.targets = params.targets.join(',')
    }
    const response = await apiClient.get<ManualUsageCleanupPreview>(
      '/api/admin/system/cleanup/usage/preview',
      { params: query }
    )
    return response.data
  },

  async getTimeSeries(
    params?: {
      from?: string
      to?: string
      start_date?: string
      end_date?: string
      preset?: string
      granularity?: 'hour' | 'day' | 'week' | 'month'
      timezone?: string
      tz_offset_minutes?: number
      user_id?: string
      user_group_id?: string
      model?: string
      provider_name?: string
    },
    options?: AdminAnalyticsRequestOptions
  ): Promise<AdminTimeSeriesPoint[]> {
    const cacheKey = buildCacheKey('admin:stats:time-series', params)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await apiClient.get<AdminTimeSeriesPoint[]>('/api/admin/stats/time-series', { params })
        return response.data
      },
      options?.skipCache ? 0 : 20 * 1000
    )
  },

}

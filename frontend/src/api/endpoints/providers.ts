import { readCatalogPages } from '../catalogPages'
import type { PaginatedResponse } from '../pagination'
import client from '../client'
import { buildCacheKey, cache, cachedRequest, dedupedRequest } from '@/utils/cache'
import type {
  ClaudeCodeAdvancedConfig,
  FailoverRulesConfig,
  PoolAdvancedConfig,
  ProviderConfig,
  ProviderType,
  ProviderWithEndpointsSummary,
  ProxyConfig,
} from './types'
import {
  normalizeChatPiiRedactionProviderConfig as normalizeChatPiiRedactionProvider,
  normalizePoolAdvancedConfig as normalizePoolAdvanced,
} from './types'

export type { ProviderWithEndpointsSummary } from './types'
interface ProviderRequestOptions {
  timeout?: number
}

interface ProviderReadOptions {
  timeout?: number
  cacheTtlMs?: number
}

/**
 * 获取 Providers 摘要（分页）
 */
export interface ProviderSummaryQuery {
  page?: number
  page_size?: number
  search?: string
  status?: string
  api_format?: string
  model_id?: string
}

export interface ProviderSummaryPageResponse extends PaginatedResponse {
  total: number
  page: number
  page_size: number
  items: ProviderWithEndpointsSummary[]
}

type ProviderSummaryResponse = ProviderSummaryPageResponse | ProviderWithEndpointsSummary[]

export type ProviderOption = Pick<ProviderWithEndpointsSummary, 'id' | 'name' | 'is_active'>

/** Pickers have no need for endpoints, health, configuration or key summaries. */
export function getProviderOptions(
  options: { routableOnly?: boolean; isCurrent?: () => boolean } = {},
): Promise<ProviderOption[]> {
  return readCatalogPages<ProviderOption>(1000, async (skip, limit) => {
    const params = {
      view: 'options',
      page: Math.floor(skip / limit) + 1,
      page_size: limit,
      ...(options.routableOnly ? { status: 'active', has_active_endpoint: true } : {}),
    }
    const { data } = await client.get<{ items: ProviderOption[]; total: number }>(
      '/api/admin/providers/summary', { params },
    )
    return data
  }, options.isCurrent)
}

function normalizeProviderSummary(
  provider: ProviderWithEndpointsSummary,
): ProviderWithEndpointsSummary {
  return {
    ...provider,
    chat_pii_redaction: normalizeChatPiiRedactionProvider(provider.chat_pii_redaction),
    pool_advanced: normalizePoolAdvanced(provider.pool_advanced),
    codex_fingerprint_convergence_enabled: provider.codex_fingerprint_convergence_enabled ?? false,
    kiro_simulated_cache_enabled: provider.kiro_simulated_cache_enabled ?? false,
    max_transfer_count: provider.max_transfer_count ?? 0,
    max_transfer_timeout_seconds: provider.max_transfer_timeout_seconds ?? 0,
    responses_websocket_enabled: provider.responses_websocket_enabled ?? false,
  }
}

export async function getProvidersSummary(
  params: ProviderSummaryQuery = {},
  options: ProviderReadOptions = {},
): Promise<ProviderSummaryPageResponse> {
  const cacheTtlMs = options.cacheTtlMs ?? 0
  const cacheKey = buildCacheKey('providers:summary', params as Record<string, unknown>)
  return cachedRequest(
    cacheKey,
    async () => {
      const response = await client.get<ProviderSummaryResponse>(
        '/api/admin/providers/summary',
        {
          params,
          timeout: options.timeout,
        },
      )
      const data = response.data
      if (Array.isArray(data)) {
        return {
          total: data.length,
          page: params.page ?? 1,
          page_size: params.page_size ?? data.length,
          items: data.map(normalizeProviderSummary),
        }
      }

      return {
        ...data,
        items: (data.items ?? []).map(normalizeProviderSummary),
      }
    },
    cacheTtlMs,
  )
}

/**
 * 获取单个 Provider 的详细信息
 */
export async function getProvider(providerId: string): Promise<ProviderWithEndpointsSummary> {
  return dedupedRequest(`providers:detail:${providerId}`, async () => {
    const response = await client.get<ProviderWithEndpointsSummary>(`/api/admin/providers/${providerId}/summary`)
    return normalizeProviderSummary(response.data)
  })
}

/**
 * 更新 Provider 基础配置
 */
export async function updateProvider(
  providerId: string,
  data: Partial<{
    name: string
    provider_type: ProviderType
    description: string | null
    website: string
    provider_priority: number
    keep_priority_on_conversion: boolean
    responses_websocket_enabled: boolean
    billing_type: 'monthly_quota' | 'pay_as_you_go' | 'free_tier'
    monthly_quota_usd: number
    quota_reset_day: number
    quota_last_reset_at: string  // 周期开始时间
    quota_expires_at: string
    rpm_limit: number | null
    // 请求配置（从 Endpoint 迁移）
    max_retries: number
    max_transfer_count: number
    max_transfer_timeout_seconds: number
    proxy: ProxyConfig | null
    cache_ttl_minutes: number  // 0表示不支持缓存，>0表示支持缓存并设置TTL(分钟)
    max_probe_interval_minutes: number
    enable_format_conversion: boolean  // 是否允许格式转换（提供商级别开关）
    is_active: boolean
    claude_code_advanced: ClaudeCodeAdvancedConfig | null
    codex_fingerprint_convergence_enabled: boolean
    pool_advanced: PoolAdvancedConfig | null
    failover_rules: FailoverRulesConfig | null
    config: ProviderConfig | null
  }>,
  requestOptions?: ProviderRequestOptions,
): Promise<ProviderWithEndpointsSummary> {
  const response = await client.patch<ProviderWithEndpointsSummary>(`/api/admin/providers/${providerId}`, data, requestOptions)
  cache.delete(`providers:detail:${providerId}`)
  if ('pool_advanced' in data) {
    cache.delete('pool:overview')
    for (const kind of ['keys', 'scores']) {
      const prefix = `pool:${kind}:${providerId}`
      cache.delete(prefix)
      cache.deleteByPrefix(`${prefix}:`)
    }
  }
  return normalizeProviderSummary(response.data)
}

/**
 * 创建 Provider
 */
export async function createProvider(
  data: {
    routing_group_id?: string
    name: string
    provider_type?: ProviderType
    description?: string
    website?: string
    billing_type?: 'monthly_quota' | 'pay_as_you_go' | 'free_tier'
    monthly_quota_usd?: number
    quota_reset_day?: number
    quota_last_reset_at?: string
    quota_expires_at?: string
    provider_priority?: number
    keep_priority_on_conversion?: boolean
    responses_websocket_enabled?: boolean
    is_active?: boolean
    max_retries?: number
    max_transfer_count?: number
    max_transfer_timeout_seconds?: number
    stream_first_byte_timeout?: number | null
    request_timeout?: number | null
    proxy?: ProxyConfig | null
    claude_code_advanced?: ClaudeCodeAdvancedConfig | null
    codex_fingerprint_convergence_enabled?: boolean
    pool_advanced?: PoolAdvancedConfig | null
    failover_rules?: FailoverRulesConfig | null
    config?: ProviderConfig | null
  }
): Promise<{ id: string; name: string; message?: string }> {
  const response = await client.post<{ id: string; name: string; message?: string }>('/api/admin/providers/', data)
  return response.data
}

/**
 * 删除 Provider
 */
export interface ProviderDeleteSubmitResponse {
  task_id: string
  status: string
  message: string
}

export interface ProviderDeleteTaskResponse {
  task_id: string
  provider_id: string
  status: string
  stage: string
  total_keys: number
  deleted_keys: number
  total_endpoints: number
  deleted_endpoints: number
  message: string
}

export async function deleteProvider(providerId: string): Promise<ProviderDeleteSubmitResponse> {
  const response = await client.delete<ProviderDeleteSubmitResponse>(`/api/admin/providers/${providerId}`)
  return response.data
}

export async function getProviderDeleteTask(
  providerId: string,
  taskId: string,
): Promise<ProviderDeleteTaskResponse> {
  const response = await client.get<ProviderDeleteTaskResponse>(
    `/api/admin/providers/${providerId}/delete-task/${taskId}`,
  )
  return response.data
}

/**
 * 测试模型连接性
 */
export interface TestModelRequest {
  provider_id: string
  model_name: string
  api_key_id?: string
  api_key_ids?: string[]
  endpoint_id?: string
  message?: string
  api_format?: string
  mode?: 'global' | 'direct' | 'pool'
  apply_model_mapping?: boolean
  mapped_model_name?: string
  request_headers?: Record<string, unknown>
  request_body?: Record<string, unknown>
  request_id?: string
}

export interface TestModelResponse {
  success: boolean
  error?: string
  attempts?: TestAttemptDetail[]
  total_candidates?: number
  total_attempts?: number
  candidate_summary?: TestCandidateSummary
  data?: {
    response?: {
      status_code?: number
      error?: string | { message?: string }
      choices?: Array<{ message?: { content?: string } }>
    }
    content_preview?: string
  }
  provider?: {
    id: string
    name: string
    provider_type?: string
  }
  model?: string
}

export async function testModel(
  data: TestModelRequest,
  options: { signal?: AbortSignal } = {},
): Promise<TestModelResponse> {
  const response = await client.post<TestModelResponse>('/api/admin/provider-query/test-model', data, {
    timeout: 10 * 60 * 1000,
    signal: options.signal,
  })
  return response.data
}

/**
 * 带故障转移的模型测试
 */
export interface TestModelFailoverRequest {
  provider_id: string
  mode: 'global' | 'direct' | 'pool'
  model_name: string
  failover_models?: string[]
  api_key_ids?: string[]
  api_format?: string
  endpoint_id?: string
  message?: string
  apply_model_mapping?: boolean
  mapped_model_name?: string
  request_headers?: Record<string, unknown>
  request_body?: Record<string, unknown>
  request_id?: string
}

export interface TestAttemptDetail {
  candidate_index: number
  retry_index?: number
  endpoint_api_format: string
  endpoint_base_url: string
  key_name: string | null
  key_id: string
  auth_type: string
  effective_model?: string | null
  status: 'success' | 'failed' | 'skipped' | 'cancelled' | 'pending' | 'streaming' | 'stream_interrupted' | 'available' | 'unused'
  skip_reason?: string | null
  error_message?: string | null
  status_code?: number | null
  latency_ms?: number | null
  request_url?: string | null
  request_headers?: Record<string, unknown> | null
  request_body?: unknown
  response_headers?: Record<string, unknown> | null
  response_body?: unknown
}

export interface TestCandidateSummary {
  total_candidates: number
  attempted: number
  success: number
  failed: number
  skipped: number
  unused: number
  pending?: number
  available?: number
  completed?: number
  stop_reason?: 'first_success' | 'exhausted' | 'all_skipped' | 'no_candidate' | 'pending' | string
  winning_candidate_index?: number | null
  winning_key_name?: string | null
  winning_key_id?: string | null
  winning_auth_type?: string | null
  winning_effective_model?: string | null
  winning_endpoint_api_format?: string | null
  winning_endpoint_base_url?: string | null
  winning_latency_ms?: number | null
  winning_status_code?: number | null
}

export interface TestModelFailoverResponse {
  success: boolean
  model: string
  provider: { id: string; name: string; provider_type?: string }
  attempts: TestAttemptDetail[]
  total_candidates: number
  total_attempts: number
  candidate_summary?: TestCandidateSummary
  data?: Record<string, unknown> | null
  error?: string | null
}

export async function testModelFailover(
  data: TestModelFailoverRequest,
  options: { signal?: AbortSignal } = {}
): Promise<TestModelFailoverResponse> {
  const normalizedModelName = typeof data.model_name === 'string' ? data.model_name.trim() : ''
  const failoverModels = Array.isArray(data.failover_models) && data.failover_models.length > 0
    ? data.failover_models
    : (normalizedModelName ? [normalizedModelName] : undefined)
  const response = await client.post<TestModelFailoverResponse>('/api/admin/provider-query/test-model-failover', {
    ...data,
    ...(failoverModels ? { failover_models: failoverModels } : {}),
  }, {
    timeout: 10 * 60 * 1000,
    signal: options.signal,
  })
  return response.data
}

/**
 * 映射预览相关类型
 */
export interface MappingMatchedModel {
  allowed_model: string
  mapping_pattern: string
}

export interface MappingMatchingGlobalModel {
  global_model_id: string
  global_model_name: string
  display_name: string
  is_active: boolean
  matched_models: MappingMatchedModel[]
}

export interface MappingMatchingKey {
  key_id: string
  key_name: string
  masked_key: string
  is_active: boolean
  allowed_models: string[]
  matching_global_models: MappingMatchingGlobalModel[]
}

export interface ProviderMappingPreviewResponse {
  provider_id: string
  provider_name: string
  keys: MappingMatchingKey[]
  total_keys: number
  total_matches: number
  // 截断提示
  truncated: boolean
  truncated_keys: number
  truncated_models: number
}

function mappingPreviewRecord(value: unknown): Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, unknown>
    : {}
}

function mappingPreviewString(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback
}

function mappingPreviewCount(value: unknown, fallback: number): number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0
    ? value
    : fallback
}

function normalizeProviderMappingPreview(
  value: unknown,
  providerId: string,
): ProviderMappingPreviewResponse {
  const source = mappingPreviewRecord(value)
  const rawKeys = Array.isArray(source.keys) ? source.keys : []
  const keys = rawKeys.map((rawKey) => {
    const key = mappingPreviewRecord(rawKey)
    const rawGlobalModels = Array.isArray(key.matching_global_models)
      ? key.matching_global_models
      : []

    return {
      key_id: mappingPreviewString(key.key_id),
      key_name: mappingPreviewString(key.key_name),
      masked_key: mappingPreviewString(key.masked_key, '***'),
      is_active: key.is_active === true,
      allowed_models: Array.isArray(key.allowed_models)
        ? key.allowed_models.filter((item): item is string => typeof item === 'string')
        : [],
      matching_global_models: rawGlobalModels.map((rawGlobalModel) => {
        const globalModel = mappingPreviewRecord(rawGlobalModel)
        const rawMatchedModels = Array.isArray(globalModel.matched_models)
          ? globalModel.matched_models
          : []

        return {
          global_model_id: mappingPreviewString(globalModel.global_model_id),
          global_model_name: mappingPreviewString(globalModel.global_model_name),
          display_name: mappingPreviewString(
            globalModel.display_name,
            mappingPreviewString(globalModel.global_model_name),
          ),
          is_active: globalModel.is_active === true,
          matched_models: rawMatchedModels.map((rawMatchedModel) => {
            const matchedModel = mappingPreviewRecord(rawMatchedModel)
            return {
              allowed_model: mappingPreviewString(matchedModel.allowed_model),
              mapping_pattern: mappingPreviewString(matchedModel.mapping_pattern),
            }
          }),
        }
      }),
    }
  })
  const inferredMatches = keys.reduce(
    (total, key) => total + key.matching_global_models.length,
    0,
  )

  return {
    provider_id: mappingPreviewString(source.provider_id, providerId),
    provider_name: mappingPreviewString(source.provider_name),
    keys,
    total_keys: mappingPreviewCount(source.total_keys, keys.length),
    total_matches: mappingPreviewCount(source.total_matches, inferredMatches),
    truncated: source.truncated === true,
    truncated_keys: mappingPreviewCount(source.truncated_keys, 0),
    truncated_models: mappingPreviewCount(source.truncated_models, 0),
  }
}

/**
 * 获取 Provider 映射预览
 */
export async function getProviderMappingPreview(
  providerId: string
): Promise<ProviderMappingPreviewResponse> {
  return dedupedRequest(`providers:mapping-preview:${providerId}`, async () => {
    const response = await client.get<ProviderMappingPreviewResponse>(`/api/admin/providers/${providerId}/mapping-preview`)
    return normalizeProviderMappingPreview(response.data, providerId)
  })
}

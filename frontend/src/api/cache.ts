/**
 * 缓存监控 API 客户端
 */

import api from './client'
import { cachedRequest, buildCacheKey } from '@/utils/cache'

export interface CacheStats {
  scheduler: string
  cache_reservation_ratio?: number
  affinity_stats: {
    storage_type: string
    total_affinities: number
    active_affinities: number | string
    cache_hits: number
    cache_misses: number
    cache_hit_rate: number
    cache_invalidations: number
    provider_switches: number
    key_switches: number
    config: {
      default_ttl: number
    }
  }
}

export interface DynamicReservationConfig {
  probe_phase_requests: number
  probe_reservation: number
  stable_min_reservation: number
  stable_max_reservation: number
  low_load_threshold: number
  high_load_threshold: number
  success_count_for_full_confidence?: number
  cooldown_hours_for_full_confidence?: number
}

export interface CacheConfig {
  cache_ttl_seconds: number
  cache_reservation_ratio: number
  dynamic_reservation?: {
    enabled: boolean
    config: DynamicReservationConfig
    description: Record<string, string>
  }
  description: {
    cache_ttl: string
    cache_reservation_ratio: string
    dynamic_reservation?: string
  }
}

export interface UserAffinity {
  affinity_key: string
  user_api_key_name: string | null
  user_api_key_prefix: string | null  // 用户 API Key 脱敏显示（前4...后4）
  is_standalone: boolean
  user_id: string | null
  username: string | null
  email: string | null
  provider_id: string
  provider_name: string | null
  endpoint_id: string
  endpoint_url: string | null
  key_id: string
  key_name: string | null
  key_prefix: string | null  // Provider Key 脱敏显示（前4...后4）
  rate_multipliers: Record<string, number> | null
  global_model_id: string | null  // 原始的 global_model_id（用于删除）
  model_name: string | null  // 模型名称（如 claude-haiku-4-5-20250514）
  model_display_name: string | null  // 模型显示名称（如 Claude Haiku 4.5）
  client_family: string | null  // 客户端类型（如 codex/opencode）
  session_hash: string | null  // 会话维度 hash，用于区分同一客户端的不同会话
  api_format: string | null  // API 格式 (claude/openai)
  created_at: number
  expire_at: number
  request_count: number
  request_count_known?: boolean
}

export interface AffinityPageOptions {
  limit: number
  offset: number
  includeSummary?: boolean
  signal?: AbortSignal
}

export interface AffinityListResponse {
  stats?: CacheStats
  config?: CacheConfig
  items: UserAffinity[]
  total: number
  matched_user_id?: string | null
}

interface AffinityDeletion {
  deleted_affinities: number
}

export const cacheApi = {
  /**
   * 获取缓存统计信息
   */
  async getStats(signal?: AbortSignal): Promise<CacheStats> {
    const response = await api.get<{ data: CacheStats }>('/api/admin/monitoring/cache/stats', { signal })
    return response.data.data
  },

  /**
   * 获取缓存配置
   */
  async getConfig(signal?: AbortSignal): Promise<CacheConfig> {
    const response = await api.get<{ data: CacheConfig }>('/api/admin/monitoring/cache/config', { signal })
    return response.data.data
  },

  /**
   * 查询用户缓存亲和性（现在返回该用户所有端点的亲和性列表）
   *
   * @param userIdentifier 用户标识符，支持：用户名、邮箱、User UUID、API Key ID
   */
  async getUserAffinity(userIdentifier: string): Promise<UserAffinity[] | null> {
    const response = await api.get<{ status: string; affinities: UserAffinity[] }>(`/api/admin/monitoring/cache/affinity/${encodeURIComponent(userIdentifier)}`)
    if (response.data.status === 'not_found') {
      return null
    }
    return response.data.affinities
  },

  /**
   * 清除用户缓存
   *
   * @param userIdentifier 用户标识符，支持：用户名、邮箱、User UUID、API Key ID
   */
  async clearUserCache(userIdentifier: string): Promise<void> {
    await api.delete(`/api/admin/monitoring/cache/users/${encodeURIComponent(userIdentifier)}`)
  },

  /**
   * 清除单条缓存亲和性
   *
   * @param affinityKey API Key ID
   * @param endpointId Endpoint ID
   * @param modelId GlobalModel ID
   * @param apiFormat API 格式 (claude/openai)
   */
  async clearSingleAffinity(
    affinityKey: string,
    endpointId: string,
    modelId: string,
    apiFormat: string,
    clientFamily?: string | null,
    sessionHash?: string | null
  ): Promise<void> {
    await api.delete(`/api/admin/monitoring/cache/affinity/${encodeURIComponent(affinityKey)}/${encodeURIComponent(endpointId)}/${encodeURIComponent(modelId)}/${encodeURIComponent(apiFormat)}`, {
      params: {
        ...(clientFamily ? { client_family: clientFamily } : {}),
        ...(sessionHash ? { session_hash: sessionHash } : {})
      }
    })
  },

  /**
   * 清除所有缓存
   */
  async clearAllCache(): Promise<{ count: number }> {
    const { data } = await api.delete<AffinityDeletion>('/api/admin/monitoring/cache')
    return { count: data.deleted_affinities }
  },

  /**
   * 清除指定Provider的所有缓存
   */
  async clearProviderCache(providerId: string): Promise<{ count: number; provider_id: string }> {
    const { data } = await api.delete<AffinityDeletion & { provider_id: string }>(
      `/api/admin/monitoring/cache/providers/${encodeURIComponent(providerId)}`
    )
    return { count: data.deleted_affinities, provider_id: data.provider_id }
  },

  /**
   * 获取缓存亲和性列表
   */
  async listAffinities(keyword?: string, page?: AffinityPageOptions): Promise<AffinityListResponse> {
    const response = await api.get<{
      data?: {
        stats?: CacheStats
        config?: CacheConfig
        items?: UserAffinity[]
        meta?: { total?: number }
        matched_user_id?: string | null
      }
    }>('/api/admin/monitoring/cache/affinities', {
      params: {
        ...(keyword && { keyword }),
        ...(page && { limit: page.limit, offset: page.offset, active_only: true }),
        ...(page?.includeSummary && { include_summary: true }),
      },
      signal: page?.signal,
    })
    const data = response.data.data ?? {}
    return {
      stats: data.stats,
      config: data.config,
      items: data.items ?? [],
      total: data.meta?.total ?? data.items?.length ?? 0,
      matched_user_id: data.matched_user_id ?? null
    }
  }
}

// 导出便捷函数
export const {
  getStats,
  getConfig,
  getUserAffinity,
  clearUserCache,
  clearAllCache,
  clearProviderCache,
  listAffinities
} = cacheApi

// ==================== Redis 缓存分类管理 API ====================

export interface RedisCacheCategory {
  key: string
  name: string
  pattern: string
  description: string
  count: number
}

export interface RedisCacheCategoriesResponse {
  model_mapping?: ModelMappingCacheStats
  available: boolean
  message?: string
  categories: RedisCacheCategory[]
  total_keys: number
}

export const redisCacheApi = {
  /**
   * 获取 Redis 缓存分类概览
   */
  async getCategories(includeMapping = false, signal?: AbortSignal): Promise<RedisCacheCategoriesResponse> {
    const response = await api.get<{ data: RedisCacheCategoriesResponse }>('/api/admin/monitoring/cache/redis-keys', {
      params: includeMapping ? { include_model_mapping: true } : undefined,
      signal,
    })
    return response.data.data
  },

  /**
   * 清除指定分类的 Redis 缓存
   */
  async clearCategory(category: string): Promise<{ status: string; message: string; category: string; deleted_count: number }> {
    const response = await api.delete<{ status: string; message: string; category: string; deleted_count: number }>(`/api/admin/monitoring/cache/redis-keys/${encodeURIComponent(category)}`)
    return response.data
  }
}

// ==================== 缓存亲和性分析 API ====================

export interface TTLAnalysisUser {
  group_id: string
  username: string | null
  email: string | null
  request_count: number
  interval_distribution: {
    within_5min: number
    within_15min: number
    within_30min: number
    within_60min: number
    over_60min: number
  }
  interval_percentages: {
    within_5min: number
    within_15min: number
    within_30min: number
    within_60min: number
    over_60min: number
  }
  percentiles: {
    p50: number | null
    p75: number | null
    p90: number | null
  }
  avg_interval_minutes: number | null
  min_interval_minutes: number | null
  max_interval_minutes: number | null
  recommended_ttl_minutes: number
  recommendation_reason: string
}

export interface TTLAnalysisResponse {
  analysis_period_hours: number
  total_users_analyzed: number
  ttl_distribution: {
    '5min': number
    '15min': number
    '30min': number
    '60min': number
  }
  users: TTLAnalysisUser[]
}

export interface CacheHitAnalysisResponse {
  analysis_period_hours: number
  total_requests: number
  requests_with_cache_hit: number
  request_cache_hit_rate: number
  total_input_tokens: number
  total_cache_read_tokens: number
  total_cache_creation_tokens: number
  token_cache_hit_rate: number
  total_cache_read_cost_usd: number
  total_cache_creation_cost_usd: number
  estimated_savings_usd: number
}

export interface IntervalTimelinePoint {
  x: string  // ISO 时间字符串
  y: number  // 间隔分钟数
  user_id?: string  // 用户 ID（仅 include_user_info=true 时存在）
  model?: string  // 模型名称
}

export interface IntervalTimelineResponse {
  analysis_period_hours: number
  total_points: number
  truncated?: boolean  // 窗口内数据超过 limit 时是否发生了均匀抽样
  points: IntervalTimelinePoint[]
  users?: Record<string, string>  // user_id -> username 映射（仅 include_user_info=true 时存在）
  models?: string[]  // 出现的模型列表
}

export const cacheAnalysisApi = {
  /**
   * 分析缓存亲和性 TTL 推荐
   */
  async analyzeTTL(params?: {
    user_id?: string
    api_key_id?: string
    hours?: number
  }, signal?: AbortSignal): Promise<TTLAnalysisResponse> {
    const response = await api.get<TTLAnalysisResponse>('/api/admin/usage/cache-affinity/ttl-analysis', { params, signal })
    return response.data
  },

  /**
   * 分析缓存命中情况
   */
  async analyzeHit(params?: {
    user_id?: string
    api_key_id?: string
    hours?: number
  }, signal?: AbortSignal): Promise<CacheHitAnalysisResponse> {
    const response = await api.get<CacheHitAnalysisResponse>('/api/admin/usage/cache-affinity/hit-analysis', { params, signal })
    return response.data
  },

  /**
   * 获取请求间隔时间线数据
   *
   * @param params.include_user_info 是否包含用户信息（用于管理员多用户视图）
   */
  async getIntervalTimeline(params?: {
    hours?: number
    limit?: number
    user_id?: string
    include_user_info?: boolean
  }): Promise<IntervalTimelineResponse> {
    const cacheKey = buildCacheKey('cache-affinity:interval-timeline', params as Record<string, unknown> | undefined)
    return cachedRequest(
      cacheKey,
      async () => {
        const response = await api.get<IntervalTimelineResponse>('/api/admin/usage/cache-affinity/interval-timeline', { params })
        return response.data
      },
      30000
    )
  }
}

// ==================== 模型映射缓存管理 API ====================

// 映射条目
export interface ModelMappingItem {
  mapping_name: string
  global_model_name: string | null
  global_model_display_name: string | null
  providers: string[]
  ttl: number | null
}

// 未映射的条目（NOT_FOUND、invalid、error）
export interface UnmappedEntry {
  mapping_name: string
  status: 'not_found' | 'invalid' | 'error'
  ttl: number | null
}

// Provider 模型映射缓存（Redis 缓存）
export interface ProviderModelMapping {
  provider_id: string
  provider_name: string
  global_model_id: string
  global_model_name: string
  global_model_display_name: string | null
  provider_model_name: string
  aliases: string[] | null
  ttl: number | null
  hit_count: number
}

export interface ModelMappingCacheStats {
  available: boolean
  message?: string
  ttl_seconds?: number
  total_keys?: number
  breakdown?: {
    model_by_id: number
    model_by_provider_global: number
    global_model_by_id: number
    global_model_by_name: number
    global_model_resolve: number
  }
  mappings?: ModelMappingItem[]
  provider_model_mappings?: ProviderModelMapping[] | null
  unmapped?: UnmappedEntry[] | null
}

export interface ClearModelMappingCacheResponse {
  status: string
  message: string
  deleted_count?: number
  model_name?: string
  deleted_keys?: string[]
}

export const modelMappingCacheApi = {
  /**
   * 获取模型映射缓存统计
   */
  async getStats(signal?: AbortSignal): Promise<ModelMappingCacheStats> {
    const response = await api.get<{ data: ModelMappingCacheStats }>('/api/admin/monitoring/cache/model-mapping/stats', { signal })
    return response.data.data
  },

  /**
   * 清除所有模型映射缓存
   */
  async clearAll(): Promise<ClearModelMappingCacheResponse> {
    const response = await api.delete<ClearModelMappingCacheResponse>('/api/admin/monitoring/cache/model-mapping')
    return response.data
  },

  /**
   * 清除指定模型名称的映射缓存
   */
  async clearByName(modelName: string): Promise<ClearModelMappingCacheResponse> {
    const response = await api.delete<ClearModelMappingCacheResponse>(`/api/admin/monitoring/cache/model-mapping/${encodeURIComponent(modelName)}`)
    return response.data
  },

  /**
   * 清除指定 Provider 和 GlobalModel 的映射缓存
   */
  async clearProviderModel(providerId: string, globalModelId: string): Promise<ClearModelMappingCacheResponse> {
    const response = await api.delete<ClearModelMappingCacheResponse>(`/api/admin/monitoring/cache/model-mapping/provider/${encodeURIComponent(providerId)}/${encodeURIComponent(globalModelId)}`)
    return response.data
  }
}

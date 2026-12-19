/**
 * Provider 操作 API
 *
 * 提供 Provider 扩展操作相关的 API：
 * - 架构管理
 * - 操作配置与认证校验
 * - 批量余额查询
 */

import client from './client'
import type { CredentialsSchema } from './providerCredentials'

// ==================== Types ====================

/** 认证类型 */
export type ConnectorAuthType = 'api_key' | 'session_login' | 'oauth' | 'cookie' | 'none'

/** 操作类型 */
export type ProviderActionType =
  | 'query_balance'
  | 'checkin'
  | 'claim_quota'
  | 'refresh_token'
  | 'get_usage'
  | 'get_models'
  | 'custom'

/** 操作状态 */
export type ActionStatus =
  | 'success'
  | 'pending'
  | 'auth_failed'
  | 'auth_expired'
  | 'rate_limited'
  | 'network_error'
  | 'parse_error'
  | 'not_configured'
  | 'not_supported'
  | 'already_done'
  | 'unknown_error'

/** 架构信息 */
export interface ArchitectureInfo {
  architecture_id: string
  display_name: string
  description: string
  credentials_schema: CredentialsSchema
  supported_auth_types: Array<{
    type: string
    display_name: string
    credentials_schema?: CredentialsSchema
  }>
  supported_actions: Array<{
    type: string
    display_name: string
    description: string
    config_schema: Record<string, unknown>
  }>
  default_connector: string | null
}

/** 余额信息 */
export interface BalanceInfo {
  total_granted: number | null
  total_used: number | null
  total_available: number | null
  expires_at: string | null
  currency: string
  extra: Record<string, unknown> & {
    // Anyrouter 签到信息
    checkin_success?: boolean | null  // true=成功, false=失败, null=已签到/跳过
    checkin_message?: string
  }
}

/** 签到信息 */
export interface CheckinInfo {
  reward: number | null
  streak_days: number | null
  next_reward: number | null
  message: string | null
  extra: Record<string, unknown>
}

/** 操作结果响应 */
export interface ActionResultResponse {
  status: ActionStatus
  action_type: ProviderActionType
  data: BalanceInfo | CheckinInfo | Record<string, unknown> | null
  message: string | null
  executed_at: string
  response_time_ms: number | null
  cache_ttl_seconds: number
}

/** 连接器配置请求 */
export interface ConnectorConfigRequest {
  auth_type: ConnectorAuthType
  config: Record<string, unknown>
  credentials: Record<string, unknown>
}

/** 操作配置请求 */
export interface ActionConfigRequest {
  enabled: boolean
  config: Record<string, unknown>
}

/** 保存配置请求 */
export interface QuotaAlertConfig {
  enabled: boolean
  threshold_amount: number
  fetch_interval_seconds: number
}

export interface SaveConfigRequest {
  architecture_id: string
  base_url?: string
  connector: ConnectorConfigRequest
  actions: Record<string, ActionConfigRequest>
  schedule: Record<string, string>
  quota_alert?: QuotaAlertConfig
}

// ==================== API Functions ====================

const BASE_URL = '/api/admin/provider-ops'

/**
 * 获取所有可用的架构
 */
export async function getArchitectures(): Promise<ArchitectureInfo[]> {
  const response = await client.get<ArchitectureInfo[]>(`${BASE_URL}/architectures`)
  return response.data
}

/** Provider 操作配置响应（脱敏） */
export interface ProviderOpsConfigResponse {
  provider_id: string
  is_configured: boolean
  architecture_id?: string
  base_url?: string
  connector?: {
    auth_type: string
    config: Record<string, unknown>
    credentials: Record<string, unknown>
  }
  quota_alert?: QuotaAlertConfig
}

/**
 * 获取 Provider 的操作配置（脱敏）
 */
export async function getProviderOpsConfig(
  providerId: string
): Promise<ProviderOpsConfigResponse> {
  const response = await client.get<ProviderOpsConfigResponse>(
    `${BASE_URL}/providers/${providerId}/config`
  )
  return response.data
}

/**
 * 保存 Provider 的操作配置
 */
export async function saveProviderOpsConfig(
  providerId: string,
  config: SaveConfigRequest
): Promise<{ success: boolean; message: string }> {
  const response = await client.put<{ success: boolean; message: string }>(
    `${BASE_URL}/providers/${providerId}/config`,
    config
  )
  return response.data
}

/**
 * 删除 Provider 的操作配置
 */
export async function deleteProviderOpsConfig(
  providerId: string
): Promise<{ success: boolean; message: string }> {
  const response = await client.delete<{ success: boolean; message: string }>(
    `${BASE_URL}/providers/${providerId}/config`
  )
  return response.data
}

/**
 * 批量查询余额
 */
export async function batchQueryBalance(
  providerIds?: string[],
  options?: { refreshCached: boolean },
): Promise<Record<string, ActionResultResponse>> {
  const response = await client.post<Record<string, ActionResultResponse>>(
    `${BASE_URL}/batch/balance`,
    providerIds,
    options ? { params: { refresh_cached: options.refreshCached } } : undefined,
  )
  return response.data
}

/** 验证认证请求 */
export interface VerifyAuthRequest {
  architecture_id: string
  base_url: string
  connector: ConnectorConfigRequest
  actions?: Record<string, ActionConfigRequest>
  schedule?: Record<string, string>
}

/** 验证认证响应 */
export interface VerifyAuthResponse {
  success: boolean
  message?: string
  data?: {
    username?: string
    display_name?: string
    email?: string
    quota?: number
    used_quota?: number
    request_count?: number
    extra?: Record<string, unknown>
  }
  updated_credentials?: Record<string, unknown>
}

/**
 * 验证 Provider 认证配置
 * 在保存前测试认证是否有效
 */
export async function verifyProviderAuth(
  providerId: string,
  config: VerifyAuthRequest
): Promise<VerifyAuthResponse> {
  const response = await client.post<VerifyAuthResponse>(
    `${BASE_URL}/providers/${providerId}/verify`,
    config
  )
  return response.data
}

/**
 * API 错误类型定义
 * 用于替代各处的 any 类型，提供类型安全的错误处理
 */

import type { AxiosError } from 'axios'

export interface ApiValidationError {
  loc: (string | number)[]
  msg: string
  type: string
  ctx?: Record<string, unknown>
}

/** The console accepts both gateway and legacy validation responses. */
export interface ApiErrorResponse {
  error?: {
    type?: string
    message?: string
    details?: Record<string, unknown>
  }
  detail?: string | { message?: string } | ApiValidationError[]
  message?: string
}

/**
 * API 错误类型
 * 封装 Axios 错误，提供类型安全的错误处理
 */
export interface ApiError extends AxiosError<ApiErrorResponse> {
  response?: AxiosError<ApiErrorResponse>['response'] & {
    data?: ApiErrorResponse
  }
}

/**
 * 类型守卫：检查是否为 API 错误
 */
export function isApiError(error: unknown): error is ApiError {
  return (
    typeof error === 'object' &&
    error !== null &&
    'response' in error
  )
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.length ? value : undefined
}

/** Extract display text without rewriting the response or exposing arbitrary fields. */
export function readApiErrorMessage(
  data: unknown,
  formatValidation?: (entry: ApiValidationError) => string,
): string | undefined {
  if (!isRecord(data)) return undefined
  const { error, detail } = data
  const primary = isRecord(error) ? text(error.message) : text(error)
  // A general HTTP error can accompany more useful field-level messages.
  if (Array.isArray(detail)) {
    const lines: string[] = []
    for (const entry of detail) {
      if (!isRecord(entry)) continue
      const msg = text(entry.msg) ?? text(entry.message)
      if (!msg) continue
      const { loc, type, ctx } = entry
      if (formatValidation && typeof type === 'string' && Array.isArray(loc) &&
        loc.every(key => typeof key === 'string' || typeof key === 'number')) {
        lines.push(formatValidation({ loc, msg, type, ctx: isRecord(ctx) ? ctx : undefined }))
      } else {
        lines.push(msg)
      }
    }
    if (lines.length) return lines.join('\n')
  }
  return primary ?? (isRecord(detail) ? text(detail.message) : text(detail)) ?? text(data.message)
}

/** Prefer the service response over generic Axios status messages. */
export function getErrorMessage(error: unknown, defaultMessage = '操作失败'): string {
  if (isApiError(error)) {
    return readApiErrorMessage(error.response?.data) ?? defaultMessage
  }
  return (isRecord(error) ? text(error.message) : text(error)) ?? defaultMessage
}

/**
 * 从错误对象中安全提取 HTTP 状态码
 */
export function getErrorStatus(error: unknown): number | undefined {
  if (isApiError(error)) {
    return error.response?.status
  }
  return undefined
}


import { translate as t } from '@/i18n'
import { ref, onUnmounted, watch } from 'vue'
import client from '@/api/client'
import { useConsolePage } from '@/composables/useConsolePage'
import type { ProviderWithEndpointsSummary } from '@/api/endpoints'
import { batchQueryBalance, getArchitectures, type ActionResultResponse, type ArchitectureInfo } from '@/api/providerOps'
import { formatBalanceExtraFromSchema, type CredentialsSchema } from '@/features/providers/auth-templates/schemaUtils'
import type { BalanceExtraItem } from '@/features/providers/auth-templates'
import { log } from '@/utils/logger'

const MAX_BALANCE_RETRIES = 3
const PENDING_BALANCE_RETRY_BASE_DELAY_MS = 12_000
const PENDING_BALANCE_RETRY_MAX_DELAY_MS = 60_000

export function useProviderBalance() {
  // 余额数据缓存 {providerId: ActionResultResponse}
  const balanceCache = ref<Record<string, ActionResultResponse>>({})
  const { canManage } = useConsolePage()
  // Editing one provider must not invalidate pending balances for other rows.
  const balanceLoads = new Map<string, symbol>()
  let disposed = false

  // 追踪待处理的定时器，用于组件卸载时清理
  const pendingTimers = new Set<ReturnType<typeof setTimeout>>()

  // 架构 schema 缓存（用于 balance extra 格式化）
  const architectureSchemas = ref<Record<string, CredentialsSchema>>({})
  const architectureSchemasLoaded = ref(false)

  // 用于触发倒计时更新的响应式计数器
  const tickCounter = ref(0)
  let tickInterval: ReturnType<typeof setInterval> | null = null

  function startTick() {
    if (tickInterval) return
    tickInterval = setInterval(() => {
      tickCounter.value++
    }, 1000)
  }

  function stopTick() {
    if (tickInterval) {
      clearInterval(tickInterval)
      tickInterval = null
    }
  }

  /** 加载架构 schema 缓存 */
  async function loadArchitectureSchemas() {
    if (architectureSchemasLoaded.value) return
    try {
      const archs: ArchitectureInfo[] = await getArchitectures()
      const schemas: Record<string, CredentialsSchema> = {}
      for (const arch of archs) {
        if (arch.credentials_schema) {
          schemas[arch.architecture_id] = arch.credentials_schema
        }
      }
      architectureSchemas.value = schemas
      architectureSchemasLoaded.value = true
    } catch {
      // 加载失败不影响主流程
    }
  }

  function resetBalances() {
    balanceLoads.clear()
    pendingTimers.forEach(clearTimeout)
    pendingTimers.clear()
    balanceCache.value = {}
  }

  watch(canManage, resetBalances, { flush: 'sync' })

  function removeBalance(id: string) {
    balanceLoads.delete(id)
    delete balanceCache.value[id]
  }

  async function loadBalances(providers: Pick<ProviderWithEndpointsSummary, 'id' | 'ops_configured'>[], fullReload = true) {
    if (fullReload) resetBalances()
    if (disposed || !canManage.value) return

    const load = Symbol()
    const sameSession = client.captureSession()
    const selected = new Set<string>()
    for (const { id, ops_configured } of providers) {
      if (!ops_configured) {
        removeBalance(id)
        selected.delete(id)
        continue
      }
      balanceLoads.set(id, load)
      selected.add(id)
    }

    async function query(ids: string[], attempt: number) {
      const owns = (id: string) => balanceLoads.get(id) === load
      const active = ids.filter(owns)
      if (!active.length || disposed || !canManage.value) return
      if (!sameSession()) {
        active.forEach(removeBalance)
        return
      }

      let results: Record<string, ActionResultResponse> = {}
      try {
        results = attempt === 0
          ? await batchQueryBalance(active)
          : await batchQueryBalance(active, { refreshCached: false })
      } catch (error) {
        log.warn('[loadBalances] 加载余额数据失败', error)
      }
      const pending: string[] = []
      for (const id of active) {
        if (!owns(id)) continue
        if (!sameSession() || !canManage.value) {
          removeBalance(id)
          continue
        }
        const result = results[id]
        if (result?.status === 'pending' && attempt < MAX_BALANCE_RETRIES) {
          pending.push(id)
          balanceCache.value[id] = result
          continue
        }
        balanceLoads.delete(id)
        if (result && result.status !== 'pending') {
          balanceCache.value[id] = result
        } else {
          // Stop the spinner on missing, failed and exhausted responses.
          balanceCache.value[id] = {
            action_type: 'query_balance', status: 'network_error', data: null,
            message: t('ui.balanceTemporarilyUnavailable'), executed_at: new Date().toISOString(),
            response_time_ms: null, cache_ttl_seconds: 0,
          }
        }
      }
      if (!pending.length) return
      const delay = Math.min(PENDING_BALANCE_RETRY_BASE_DELAY_MS * 2 ** attempt, PENDING_BALANCE_RETRY_MAX_DELAY_MS)
      const timer = setTimeout(() => {
        pendingTimers.delete(timer)
        void query(pending, attempt + 1)
      }, delay)
      pendingTimers.add(timer)
    }
    await query([...selected], 0)
  }

  /**
   * 类型守卫：检查是否为 BalanceInfo（简化版）
   */
  function isBalanceInfo(data: unknown): data is { total_available: number | null; currency: string } {
    if (typeof data !== 'object' || data === null) return false
    if (!('total_available' in data) || !('currency' in data)) return false
    const d = data as Record<string, unknown>
    if (d.total_available !== null && typeof d.total_available !== 'number') return false
    if (typeof d.currency !== 'string') return false
    return true
  }

  // 获取 provider 的余额显示
  function getProviderBalance(providerId: string): { available: number | null; currency: string } | null {
    const result = balanceCache.value[providerId]
    // auth_expired 时余额数据仍有效（只是签到 Cookie 失效）
    if (!result || (result.status !== 'success' && result.status !== 'auth_expired') || !result.data) {
      return null
    }
    if (!isBalanceInfo(result.data)) {
      return null
    }
    return {
      available: result.data.total_available,
      currency: result.data.currency || 'USD',
    }
  }

  // 获取 provider 余额明细（balance + points 分开显示）
  function getProviderBalanceBreakdown(providerId: string): { balance: number; points: number; currency: string } | null {
    const result = balanceCache.value[providerId]
    if (!result || (result.status !== 'success' && result.status !== 'auth_expired') || !result.data) {
      return null
    }
    const data = result.data as Record<string, unknown>
    const extra = typeof data.extra === 'object' && data.extra !== null
      ? data.extra as Record<string, unknown>
      : null
    if (!extra || typeof extra.balance !== 'number' || typeof extra.points !== 'number') {
      return null
    }
    return {
      balance: extra.balance,
      points: extra.points,
      currency: typeof data.currency === 'string' && data.currency ? data.currency : 'USD',
    }
  }

  // 获取 provider 余额查询的错误状态
  function getProviderBalanceError(providerId: string): { status: string; message: string } | null {
    const result = balanceCache.value[providerId]
    if (!result) {
      return null
    }
    // pending 状态不是错误，正在加载中
    if (result.status === 'pending') {
      return null
    }
    // 认证失败或过期
    if (result.status === 'auth_failed' || result.status === 'auth_expired') {
      return {
        status: result.status,
        message: result.message || t('providers.migration.authenticationFaileddda97a'),
      }
    }
    // 其他错误
    if (result.status !== 'success') {
      return {
        status: result.status,
        message: result.message || t('providers.migration.queryFailed381ea3'),
      }
    }
    return null
  }

  // 检查余额是否正在加载中
  function isBalanceLoading(providerId: string): boolean {
    const result = balanceCache.value[providerId]
    return result?.status === 'pending'
  }

  // 获取 provider 的签到信息（从 extra 字段）
  function getProviderCheckin(providerId: string): { success: boolean | null; message: string } | null {
    const result = balanceCache.value[providerId]
    if (!result || result.status !== 'success' || !result.data) {
      return null
    }
    const data = result.data as Record<string, unknown>
    const extra = typeof data.extra === 'object' && data.extra !== null
      ? data.extra as Record<string, unknown>
      : null
    if (!extra || (extra.checkin_success !== null && typeof extra.checkin_success !== 'boolean')) {
      return null
    }
    return {
      success: extra.checkin_success,
      message: typeof extra.checkin_message === 'string' ? extra.checkin_message : '',
    }
  }

  // 获取 provider 的 Cookie 失效状态（从 extra 字段）
  function getProviderCookieExpired(providerId: string): { expired: boolean; message: string } | null {
    const result = balanceCache.value[providerId]
    if (!result || !result.data) {
      return null
    }
    if (result.status !== 'success' && result.status !== 'auth_expired') {
      return null
    }
    const data = result.data as Record<string, unknown>
    const extra = typeof data.extra === 'object' && data.extra !== null
      ? data.extra as Record<string, unknown>
      : null
    if (!extra || !extra.cookie_expired) {
      return null
    }
    return {
      expired: true,
      message: typeof extra.cookie_expired_message === 'string' ? extra.cookie_expired_message : t('providers.migration.cookieExpiredd72730'),
    }
  }

  // 格式化余额显示
  function formatBalanceDisplay(balance: { available: number | null; currency: string } | null): string {
    if (!balance || balance.available == null) {
      return '-'
    }
    const symbol = balance.currency === 'USD' ? '$' : balance.currency
    return `${symbol}${balance.available.toFixed(2)}`
  }

  // 格式化重置倒计时（从 Unix 时间戳）
  function formatResetCountdown(resetsAt: number): string {
    // 依赖 tickCounter 触发响应式更新
    void tickCounter.value

    const now = Date.now() / 1000
    const diff = resetsAt - now

    if (diff <= 0) return t('ui.resettingSoon')

    const totalHours = Math.floor(diff / 3600)
    const minutes = Math.floor((diff % 3600) / 60)
    const seconds = Math.floor(diff % 60)

    const pad = (n: number) => n.toString().padStart(2, '0')

    if (totalHours > 0) {
      return `${totalHours}:${pad(minutes)}:${pad(seconds)}`
    }
    return `${minutes}:${pad(seconds)}`
  }

  // 获取 provider 余额的额外信息（如窗口限额）
  function getProviderBalanceExtra(providerId: string, architectureId?: string): BalanceExtraItem[] {
    if (!architectureId) return []

    const result = balanceCache.value[providerId]
    // auth_expired 时余额数据仍有效（只是签到 Cookie 失效）
    if (!result || (result.status !== 'success' && result.status !== 'auth_expired') || !result.data) {
      return []
    }

    const data = result.data as Record<string, unknown>
    const extra = typeof data.extra === 'object' && data.extra !== null
      ? data.extra as Record<string, unknown>
      : null
    if (!extra) return []

    // 从 schema 缓存中获取格式化配置
    const schema = architectureSchemas.value[architectureId]
    if (!schema) return []

    return formatBalanceExtraFromSchema(schema, extra)
  }

  // 配额已用颜色（根据使用比例）
  function getQuotaUsedColorClass(provider: ProviderWithEndpointsSummary): string {
    const used = provider.monthly_used_usd ?? 0
    const quota = provider.monthly_quota_usd ?? 0
    if (quota <= 0) return 'text-foreground'
    const ratio = used / quota
    if (ratio >= 0.9) return 'text-red-600 dark:text-red-400'
    if (ratio >= 0.7) return 'text-amber-600 dark:text-amber-400'
    return 'text-foreground'
  }

  // 组件卸载时清理
  function cleanup() {
    disposed = true
    resetBalances()
    stopTick()
  }

  onUnmounted(cleanup)

  return {
    balanceCache,
    removeBalance,
    loadArchitectureSchemas,
    loadBalances,
    getProviderBalance,
    getProviderBalanceBreakdown,
    getProviderBalanceError,
    isBalanceLoading,
    getProviderCheckin,
    getProviderCookieExpired,
    formatBalanceDisplay,
    formatResetCountdown,
    getProviderBalanceExtra,
    getQuotaUsedColorClass,
    tickCounter,
    startTick,
    stopTick,
  }
}

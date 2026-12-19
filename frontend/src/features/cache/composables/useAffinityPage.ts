import { computed, onMounted, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { cacheApi, type CacheConfig, type CacheStats, type UserAffinity } from '@/api/cache'
import { useLatestRequest } from '@/composables/useLatestRequest'
import { useToast } from '@/composables/useToast'
import { useI18n } from '@/i18n'
import { formatRemainingTime } from '@/utils/format'
import { log } from '@/utils/logger'

export const affinityPageSizeKey = 'cache-monitoring-page-size'

function savedSize() {
  try {
    const value = Number(localStorage.getItem(affinityPageSizeKey))
    if ([10, 20, 50, 100].includes(value)) return value
  } catch { /* Storage is optional. */ }
  return 20
}

function seconds(value: number | string): number {
  if (typeof value === 'string' && !Number.isFinite(+value)) {
    return Date.parse(value) / 1000
  }
  return Number(value)
}

export function useAffinityPage() {
  const { t } = useI18n()
  const { error: showError } = useToast()
  const request = useLatestRequest()
  const stats = shallowRef<CacheStats | null>(null)
  const config = shallowRef<CacheConfig | null>(null)
  const affinityList = shallowRef<UserAffinity[]>([])
  const tableKeyword = ref('')
  const currentPage = ref(1)
  const pageSize = ref(savedSize())
  const total = ref(0)
  const failed = ref(false)
  const searching = ref(false)
  const listLoading = computed(() => searching.value || request.loading.value)
  const currentTime = ref(Math.floor(Date.now() / 1000))
  const nextExpiry = computed(() => Math.min(...affinityList.value.map(item => item.expire_at)))
  let debounce: ReturnType<typeof setTimeout> | undefined
  let timer: ReturnType<typeof setInterval> | undefined

  function getRemainingTime(expireAt?: number) {
    return formatRemainingTime(expireAt, currentTime.value)
  }

  function load(page: number, size: number, refreshSummary = false) {
    clearTimeout(debounce)
    const keyword = tableKeyword.value.trim() || undefined
    const includeSummary = refreshSummary || !stats.value || !config.value
    searching.value = false
    failed.value = false
    return request.run(async signal => {
      const read = (index: number, summary: boolean) => cacheApi.listAffinities(keyword, {
        limit: size, offset: (index - 1) * size, includeSummary: summary, signal,
      })
      const first = await read(page, includeSummary)
      signal.throwIfAborted()
      // The last page may disappear after expiration or deletion.
      const target = Math.min(page, Math.max(1, Math.ceil(first.total / size)))
      const result = target < page && first.total > 0 ? await read(target, false) : first
      signal.throwIfAborted()
      // Older gateways return just items and pagination metadata.
      const [nextStats, nextConfig] = await Promise.allSettled([
        first.stats ?? (includeSummary ? cacheApi.getStats(signal) : stats.value),
        first.config ?? (includeSummary ? cacheApi.getConfig(signal) : config.value),
      ])
      return { result, target, nextStats, nextConfig }
    }, ({ result, target, nextStats, nextConfig }) => {
      if (nextStats.status === 'fulfilled') stats.value = nextStats.value
      else showError(t('ui.failedToLoadCacheStatistics'))
      if (nextConfig.status === 'fulfilled') config.value = nextConfig.value
      else log.warn('Cache settings unavailable', nextConfig.reason)
      currentPage.value = target
      pageSize.value = size
      currentTime.value = Math.floor(Date.now() / 1000)
      total.value = result.total
      affinityList.value = result.items.map(item => ({ ...item, expire_at: seconds(item.expire_at) }))
        .filter(item => item.expire_at > currentTime.value)
      updateTimer()
    }, error => {
      failed.value = true
      affinityList.value = []
      total.value = 0
      updateTimer()
      showError(t('ui.failedToLoadCacheList'))
      log.error('Cache list unavailable', error)
    })
  }

  function refreshAffinities() {
    return load(searching.value ? 1 : currentPage.value, pageSize.value, true)
  }

  function changePage(page: number) {
    if (page !== currentPage.value && !listLoading.value) {
      return load(page, pageSize.value)
    }
  }

  function changeSize(size: number) {
    if (size !== pageSize.value) return load(1, size)
  }

  watch(tableKeyword, value => {
    clearTimeout(debounce)
    request.cancel()
    currentPage.value = 1
    searching.value = true
    if (value.trim()) {
      debounce = setTimeout(() => void load(1, pageSize.value), 350)
    } else {
      void load(1, pageSize.value)
    }
  }, { flush: 'sync' })

  function tick() {
    currentTime.value = Math.floor(Date.now() / 1000)
    if (currentTime.value < nextExpiry.value || listLoading.value) return
    affinityList.value = affinityList.value.filter(item => item.expire_at > currentTime.value)
    void refreshAffinities()
  }

  function updateTimer() {
    clearInterval(timer)
    if (affinityList.value.length && !document.hidden) {
      tick()
      timer = setInterval(tick, 1000)
    }
  }

  onMounted(() => document.addEventListener('visibilitychange', updateTimer))
  onScopeDispose(() => {
    document.removeEventListener('visibilitychange', updateTimer)
    clearTimeout(debounce)
    clearInterval(timer)
  })

  return {
    stats, config, affinityList, tableKeyword, currentPage, pageSize, total,
    failed, listLoading, changePage, changeSize, getRemainingTime, refreshAffinities,
  }
}

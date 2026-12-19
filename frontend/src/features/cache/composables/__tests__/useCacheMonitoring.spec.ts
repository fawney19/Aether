import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, type App } from 'vue'
import { useTTLAnalysis } from '@/composables/useTTLAnalysis'
import { affinityPageSizeKey, useAffinityPage } from '../useAffinityPage'
import { useCacheInventory } from '../useCacheInventory'
import { cache } from '@/utils/cache'

const { get, showError } = vi.hoisted(() => ({ get: vi.fn(), showError: vi.fn() }))
vi.mock('@/api/client', () => ({ default: { get } }))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ error: showError }) }))

let app: App
function mount<T>(setup: () => T): T {
  let store!: T
  app = createApp({
    setup() {
      store = setup()
      return () => null
    },
  })
  app.mount(document.createElement('div'))
  return store
}

const base = '/api/admin/monitoring/cache/'
function page(id: string, total: number, ttl = 300) {
  return { data: { data: {
    items: id ? [{ affinity_key: id, expire_at: Math.floor(Date.now() / 1000) + ttl }] : [],
    meta: { total }, stats: { scheduler: 'cache_aware' }, config: { cache_ttl_seconds: 300 },
  } } }
}
beforeEach(() => {
  vi.useFakeTimers()
  vi.resetAllMocks()
  cache.clear()
  localStorage.removeItem(affinityPageSizeKey)
})
afterEach(() => {
  app.unmount()
  vi.useRealTimers()
  localStorage.removeItem(affinityPageSizeKey)
})

describe('cache monitoring reads', () => {
  it('loads the first view in two reads, honors saved size and pages beyond 100', async () => {
    localStorage.setItem(affinityPageSizeKey, '50')
    get.mockResolvedValueOnce(page('first', 125))
      .mockResolvedValueOnce({ data: { data: { categories: [], model_mapping: { total_keys: 12 } } } })
      .mockResolvedValueOnce(page('last', 125))
    const { list, inventory } = mount(() => ({ list: useAffinityPage(), inventory: useCacheInventory() }))
    await Promise.all([list.refreshAffinities(), inventory.refreshInventory()])
    expect(get).toHaveBeenCalledTimes(2)
    expect(get.mock.calls[0][0]).toBe(`${base}affinities`)
    expect(get.mock.calls[0][1].params).toEqual({ offset: 0, limit: 50, active_only: true, include_summary: true })
    expect(get.mock.calls[1][1].params).toEqual({ include_model_mapping: true })
    expect(inventory.modelMappingStats.value?.total_keys).toBe(12)
    expect(list.total.value).toBe(125)
    await list.changePage(3)
    expect(get).toHaveBeenCalledTimes(3)
    expect(get.mock.calls[2][1].params).toEqual({ offset: 100, limit: 50, active_only: true })
    expect(list.affinityList.value[0].affinity_key).toBe('last')
    expect(list.currentPage.value).toBe(3)
  })

  it('keeps legacy responses usable, with independent failures', async () => {
    get.mockResolvedValueOnce({ data: { data: { items: [], meta: { total: 0 } } } })
      .mockResolvedValueOnce({ data: { data: { scheduler: 'old' } } })
      .mockResolvedValueOnce({ data: { data: { cache_ttl_seconds: 90 } } })
      .mockResolvedValueOnce({ data: { data: { categories: [] } } })
      .mockRejectedValueOnce(new Error('mapping unavailable'))
    const { list, inventory } = mount(() => ({ list: useAffinityPage(), inventory: useCacheInventory() }))
    await list.refreshAffinities()
    await inventory.refreshInventory()
    expect(get.mock.calls.map(c => c[0])).toEqual([
      'affinities', 'stats', 'config', 'redis-keys', 'model-mapping/stats',
    ].map(s => base + s))
    expect(list.stats.value?.scheduler).toBe('old')
    expect(list.config.value?.cache_ttl_seconds).toBe(90)
    expect(inventory.redisCacheData.value?.categories).toEqual([])
    expect(showError).toHaveBeenCalledTimes(1)
  })

  it('discards late results and keeps the filter when refreshing or resetting', async () => {
    const list = mount(useAffinityPage)
    let resolve!: (result: ReturnType<typeof page>) => void
    get.mockReturnValueOnce(new Promise(done => { resolve = done }))
      .mockResolvedValueOnce(page('right', 1))
      .mockResolvedValueOnce(page('fresh', 1))
      .mockResolvedValueOnce(page('all', 10))
    const old = list.refreshAffinities()
    list.tableKeyword.value = 'first'
    list.tableKeyword.value = ' right '
    expect(get.mock.calls[0][1].signal.aborted).toBe(true)
    await vi.advanceTimersByTimeAsync(350)
    expect(get).toHaveBeenCalledTimes(2)
    expect(get.mock.calls[1][1].params.keyword).toBe('right')
    resolve(page('stale', 1))
    await old
    expect(list.affinityList.value[0].affinity_key).toBe('right')
    await list.refreshAffinities()
    expect(get.mock.calls[2][1].params.keyword).toBe('right')
    list.tableKeyword.value = ''
    await vi.advanceTimersByTimeAsync(0)
    expect(get.mock.calls[3][1].params.keyword).toBeUndefined()
    expect(list.total.value).toBe(10)
    expect(showError).not.toHaveBeenCalled()
  })

  it('moves back when the last record expires, without polling an empty page', async () => {
    get.mockResolvedValueOnce(page('first', 21))
      .mockResolvedValueOnce(page('last', 21, 1))
      .mockResolvedValueOnce(page('', 20))
      .mockResolvedValueOnce(page('remaining', 20))
      .mockResolvedValueOnce(page('', 0))
    const list = mount(useAffinityPage)
    await list.refreshAffinities()
    await list.changePage(2)
    await vi.advanceTimersByTimeAsync(1000)
    expect(get).toHaveBeenCalledTimes(4)
    expect(list.currentPage.value).toBe(1)
    expect(list.affinityList.value[0].affinity_key).toBe('remaining')
    await list.refreshAffinities()
    await vi.advanceTimersByTimeAsync(600_000)
    expect(get).toHaveBeenCalledTimes(5)
    expect(list.total.value).toBe(0)
  })

  it('does not restore a previous user timeline after switching accounts in the chart', async () => {
    let resolve!: (r: unknown) => void
    get.mockReturnValueOnce(new Promise(done => { resolve = done }))
      .mockResolvedValueOnce({ data: { total_points: 2, points: [] } })
    const analysis = mount(useTTLAnalysis)
    const old = analysis.toggleUserExpand('a')
    await analysis.toggleUserExpand('b')
    resolve({ data: { total_points: 10, points: [] } })
    await old
    expect(analysis.expandedUserId.value).toBe('b')
    expect(analysis.userTimelineData.value?.total_points).toBe(2)
    await analysis.toggleUserExpand('b')
    expect(analysis.userTimelineData.value).toBeNull()
  })

  it('cancels both old analysis reads when the window changes', async () => {
    const analysis = mount(useTTLAnalysis)
    const late: Array<(r: unknown) => void> = []
    get.mockImplementationOnce(() => new Promise(done => late.push(done)))
      .mockImplementationOnce(() => new Promise(done => late.push(done)))
      .mockResolvedValueOnce({ data: { total_users_analyzed: 3 } })
      .mockResolvedValueOnce({ data: { request_cache_hit_rate: 52 } })
    const first = analysis.refreshAnalysis()
    analysis.analysisHours.value = '72'
    await vi.advanceTimersByTimeAsync(0)
    expect(get.mock.calls.slice(0, 2).every(call => call[1].signal.aborted)).toBe(true)
    expect(get.mock.calls.slice(2).map(call => call[1].params.hours)).toEqual([72, 72])
    late.forEach(finish => finish({ data: {} }))
    await first
    expect(analysis.ttlAnalysis.value?.total_users_analyzed).toBe(3)
    expect(analysis.hitAnalysis.value?.request_cache_hit_rate).toBe(52)
    expect(analysis.isLoading.value).toBe(false)
  })
})

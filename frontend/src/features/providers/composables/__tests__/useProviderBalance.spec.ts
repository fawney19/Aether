import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, ref, type App } from 'vue'
import client from '@/api/client'
import type { ActionResultResponse } from '@/api/providerOps'
import { useProviderBalance } from '../useProviderBalance'

const api = vi.hoisted(() => ({
  batchQueryBalance: vi.fn<() => Promise<Record<string, ActionResultResponse>>>(),
  getArchitectures: vi.fn().mockResolvedValue([]),
}))

vi.mock('@/api/providerOps', () => api)

let app: App | undefined
let root: HTMLDivElement

function mountBalance(canManage = ref(true)) {
  let balance!: ReturnType<typeof useProviderBalance>
  root = document.createElement('div')
  app = createApp({
    setup() {
      balance = useProviderBalance()
      return () => null
    },
  })
  app.provide('aether:console-page', { canManage })
  app.mount(root)
  return balance
}

function result(status: ActionResultResponse['status'], available: number): ActionResultResponse {
  return {
    status,
    action_type: 'query_balance',
    data: { total_available: available, currency: 'USD', extra: {} },
    message: null,
    executed_at: '2026-09-07T00:00:00Z',
    response_time_ms: 0,
    cache_ttl_seconds: 0,
  }
}

beforeEach(() => {
  vi.useFakeTimers()
  api.batchQueryBalance.mockReset()
})

afterEach(() => {
  app?.unmount()
  app = undefined
  root?.remove()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

describe('provider balance refresh', () => {
  it('does not overwrite a newer refresh with an older pending retry', async () => {
    const balance = mountBalance()
    const providers = [{ id: 'provider-1', ops_configured: true }]
    let resolveRetry!: (value: Record<string, ActionResultResponse>) => void
    api.batchQueryBalance
      .mockResolvedValueOnce({ 'provider-1': result('pending', 0) })
      .mockImplementationOnce(() => new Promise(resolve => { resolveRetry = resolve }))
      .mockResolvedValueOnce({ 'provider-1': result('success', 20) })

    await balance.loadBalances(providers)
    await vi.advanceTimersByTimeAsync(12_000)
    await balance.loadBalances(providers)
    resolveRetry({ 'provider-1': result('success', 10) })
    await Promise.resolve()

    expect(balance.getProviderBalance('provider-1')).toEqual({ available: 20, currency: 'USD' })
  })

  it('ignores a pending response after unmount', async () => {
    const balance = mountBalance()
    let resolveLoad!: (value: Record<string, ActionResultResponse>) => void
    api.batchQueryBalance.mockImplementationOnce(() => new Promise(resolve => { resolveLoad = resolve }))
    const loading = balance.loadBalances([{ id: 'provider-1', ops_configured: true }])
    app?.unmount()
    app = undefined
    resolveLoad({ 'provider-1': result('pending', 10) })
    await loading

    expect(balance.balanceCache.value).toEqual({})
    expect(vi.getTimerCount()).toBe(0)
  })

  it('skips read-only users and clears pending balances when access changes', async () => {
    const allowed = ref(false)
    const balance = mountBalance(allowed)
    const rows = [{ id: 'a', ops_configured: true }]
    await balance.loadBalances(rows)
    expect(api.batchQueryBalance).not.toHaveBeenCalled()
    allowed.value = true
    api.batchQueryBalance.mockResolvedValueOnce({ a: result('pending', 0) })
    await balance.loadBalances(rows)
    allowed.value = false
    expect(balance.balanceCache.value).toEqual({})
    expect(vi.getTimerCount()).toBe(0)
    await vi.advanceTimersByTimeAsync(60_000)
    expect(api.batchQueryBalance).toHaveBeenCalledOnce()
  })

  it('never retries in a different session', async () => {
    let same = true
    vi.spyOn(client, 'captureSession').mockReturnValue(() => same)
    const balance = mountBalance()
    api.batchQueryBalance.mockResolvedValueOnce({ a: result('pending', 0) })
    await balance.loadBalances([{ id: 'a', ops_configured: true }])
    same = false
    await vi.advanceTimersByTimeAsync(12_000)
    expect(api.batchQueryBalance).toHaveBeenCalledOnce()
    expect(balance.balanceCache.value).toEqual({})
  })

  it('deduplicates ids and only polls providers still pending in this batch', async () => {
    const balance = mountBalance()
    const a = { id: 'a', ops_configured: true }
    const b = { id: 'b', ops_configured: true }
    api.batchQueryBalance
      .mockResolvedValueOnce({ a: result('pending', 0), b: result('pending', 0) })
      .mockResolvedValueOnce({ b: result('success', 12) })
      .mockResolvedValueOnce({ a: result('success', 6), b: result('success', 0) })
    await balance.loadBalances([a, b, a])
    await balance.loadBalances([b], false)
    await vi.advanceTimersByTimeAsync(12_000)
    expect(api.batchQueryBalance.mock.calls).toEqual([[['a', 'b']], [['b']], [['a'], { refreshCached: false }]])
    expect(balance.getProviderBalance('a')?.available).toBe(6)
    expect(balance.getProviderBalance('b')?.available).toBe(12)
  })

  it('ends loading after the last pending retry and preserves initial business errors', async () => {
    const balance = mountBalance()
    api.batchQueryBalance.mockResolvedValue({ a: result('pending', 0), b: result('auth_failed', 0) })
    await balance.loadBalances([{ id: 'a', ops_configured: true }, { id: 'b', ops_configured: true }])
    expect(balance.getProviderBalanceError('b')?.status).toBe('auth_failed')
    await vi.runAllTimersAsync()
    expect(api.batchQueryBalance).toHaveBeenCalledTimes(4)
    expect(vi.getTimerCount()).toBe(0)
    expect(balance.isBalanceLoading('a')).toBe(false)
    expect(balance.getProviderBalanceError('a')?.status).toBe('network_error')
  })

  it('preserves zero balances and false check-in results', async () => {
    const balance = mountBalance()
    api.batchQueryBalance.mockResolvedValueOnce({
      'provider-1': {
        ...result('success', 0),
        data: {
          total_available: 0,
          currency: 'USD',
          extra: { balance: 0, points: 0, checkin_success: false, checkin_message: 'try again' },
        },
      },
    })
    await balance.loadBalances([{ id: 'provider-1', ops_configured: true }])

    expect(balance.getProviderBalanceBreakdown('provider-1')).toEqual({ balance: 0, points: 0, currency: 'USD' })
    expect(balance.getProviderCheckin('provider-1')).toEqual({ success: false, message: 'try again' })
  })
})

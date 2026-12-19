import { createApp } from 'vue'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getPluginCatalog, listProviderPlugins, type PluginCatalog } from '@/api/providerPlugins'
import { usePluginCatalog } from '../usePluginCatalog'
import { usePluginInventory } from '../usePluginInventory'

vi.mock('@/api/providerPlugins', () => ({
  getPluginCatalog: vi.fn(),
  listProviderPlugins: vi.fn(),
}))

const auth = vi.hoisted(() => ({ user: { id: 'first' }, canOperateAdmin: true }))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => auth }))

beforeEach(() => {
  vi.resetAllMocks()
  auth.user.id = 'first'
  auth.canOperateAdmin = true
})

function pending<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: Error) => void
  const promise = new Promise<T>((accept, fail) => {
    resolve = accept
    reject = fail
  })
  return { promise, resolve, reject }
}

describe('plugin snapshots', () => {
  const release = { id: 'relay', version: '1', formats: ['openai:chat'] }

  it('keeps a newer catalog when an older request fails last', async () => {
    const state = createApp({}).runWithContext(usePluginCatalog)
    const older = pending<PluginCatalog>()
    vi.mocked(getPluginCatalog).mockReturnValueOnce(older.promise)
      .mockResolvedValueOnce({ plugins: [release] })
    const first = state.refreshCatalog()
    await state.refreshCatalog()
    older.reject(new Error('old request'))
    await first
    expect(state.catalogError.value).toBe('')
    expect(state.releasesById.value.get(release.id)).toEqual([release])
    expect(state.catalogLoading.value).toBe(false)
  })

  it('does not publish old results while a newer request is pending', async () => {
    const state = createApp({}).runWithContext(usePluginCatalog)
    const newer = pending<PluginCatalog>()
    vi.mocked(getPluginCatalog).mockResolvedValueOnce({ plugins: [release] })
      .mockReturnValueOnce(newer.promise)
    const first = state.refreshCatalog()
    const second = state.refreshCatalog()
    await first
    expect(state.catalogLoading.value).toBe(true)
    expect(state.releasesById.value.size).toBe(0)
    newer.reject(new Error('catalog unavailable'))
    await second
    expect(state.catalogError.value).toBeTruthy()
    expect(state.catalogLoading.value).toBe(false)
    expect(state.catalog.value.plugins).toEqual([])
  })

  it.each(['account', 'permission'])('drops pending edits after a change in %s', async kind => {
    const state = createApp({}).runWithContext(usePluginInventory)
    const decision = pending<boolean>()
    const action = vi.fn(async () => {})
    vi.mocked(listProviderPlugins).mockResolvedValueOnce([])
    await state.refreshInstalled()
    const change = state.change(action, () => decision.promise)
    if (kind === 'account') auth.user.id = 'second'
    else auth.canOperateAdmin = false
    decision.resolve(true)
    await change
    expect(action).not.toHaveBeenCalled()
    expect(state.busy.value).toBe(false)
  })

  it('serializes changes across confirmation and reload', async () => {
    const state = createApp({}).runWithContext(usePluginInventory)
    const decision = pending<boolean>()
    const reload = pending<[]>()
    const action = vi.fn(async () => {})
    vi.mocked(listProviderPlugins).mockResolvedValueOnce([]).mockReturnValueOnce(reload.promise)
    await state.refreshInstalled()
    const first = state.change(action, () => decision.promise)
    await state.change(action)
    expect(action).not.toHaveBeenCalled()
    decision.resolve(true)
    await vi.waitFor(() => expect(listProviderPlugins).toHaveBeenCalledTimes(2))
    await state.change(action)
    await state.refreshInstalled()
    expect(action).toHaveBeenCalledTimes(1)
    expect(listProviderPlugins).toHaveBeenCalledTimes(2)
    expect(state.canManage.value).toBe(false)
    reload.resolve([])
    await first
    expect(state.canManage.value).toBe(true)
  })
})

import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import client from '@/api/client'
import { readCatalogPages } from '@/api/catalogPages'
import { getGlobalModels, getGlobalModelOptions } from '@/api/endpoints/globalModels'
import { getProviderModels } from '@/api/endpoints/models'
import { getProviderKeys, refreshProviderQuota } from '@/api/endpoints/keys'
import { getProviderOptions } from '@/api/endpoints/providers'

describe('complete catalog selections', () => {
  const http = client['client']
  const original = http.defaults.adapter
  const catalog = Array.from({ length: 1003 }, (_, n) => ({
    id: String(n),
    provider_model_name: String(1003 - n).padStart(4, '0'),
  }))
  const ranges: [number, number][] = []

  beforeEach(() => {
    client.setToken('temporary')
    ranges.length = 0
    http.defaults.adapter = async config => {
      const { skip, limit } = config.params
      ranges.push([skip, limit])
      const items = catalog.slice(skip, skip + limit)
      const data = config.url === '/api/admin/models/global' ? { models: items, total: catalog.length } : items
      return { config, data, status: 200, statusText: 'OK', headers: {} }
    }
  })

  afterEach(() => {
    http.defaults.adapter = original
    client.clearAuth(false, false)
  })

  it('reads provider model pages within the gateway limit and keeps name order', async () => {
    const models = await getProviderModels('fixture')
    expect(ranges).toEqual([[0, 500], [500, 500], [1000, 500]])
    expect(models.map(model => model.id)).toEqual([...catalog].reverse().map(model => model.id))
  })

  it('leaves explicit pagination on the server', async () => {
    expect(await getProviderModels('fixture', { skip: 10, limit: 5 })).toEqual(catalog.slice(10, 15))
    expect((await getGlobalModels({ skip: 15, limit: 10 })).models).toEqual(catalog.slice(15, 25))
    expect(ranges).toEqual([[10, 5], [15, 10]])
  })

  it('reads the last global model and key without repeating previous pages', async () => {
    expect(await getGlobalModels({ is_active: true }, { all: true })).toEqual({ models: catalog, total: 1003 })
    expect(ranges).toEqual([[0, 1000], [1000, 1000]])
    ranges.length = 0
    expect(await getProviderKeys('fixture')).toEqual(catalog)
    expect(ranges).toEqual([[0, 1000], [1000, 1000]])
  })

  it('sends the options projection and filters on every page', async () => {
    const calls: object[] = []
    http.defaults.adapter = async config => {
      const { page, page_size, skip, limit } = config.params
      calls.push(config.params)
      const total = catalog.length
      const data = config.url === '/api/admin/providers/summary'
        ? { items: catalog.slice((page - 1) * page_size, page * page_size), total }
        : { models: catalog.slice(skip, skip + limit), total }
      return { config, data, status: 200, statusText: 'OK', headers: {} }
    }
    expect(await getProviderOptions({ routableOnly: true })).toEqual(catalog)
    expect(await getGlobalModelOptions({ activeOnly: true })).toEqual(catalog)
    expect(calls).toEqual([
      { page: 1, page_size: 1000, view: 'options', status: 'active', has_active_endpoint: true },
      { page: 2, page_size: 1000, view: 'options', status: 'active', has_active_endpoint: true },
      { skip: 0, limit: 1000, view: 'options', is_active: true },
      { skip: 1000, limit: 1000, view: 'options', is_active: true },
    ])
  })

  it('does not broaden an explicit empty quota selection to all keys', async () => {
    const bodies: unknown[] = []
    http.defaults.adapter = async config => {
      expect(config.url).toBe('/api/admin/endpoints/providers/p/refresh-quota')
      bodies.push(config.data ? JSON.parse(config.data) : undefined)
      return { config, data: {}, status: 200, statusText: 'OK', headers: {} }
    }
    await refreshProviderQuota('p', [])
    await refreshProviderQuota('p', ['one'])
    await refreshProviderQuota('p')
    expect(bodies).toEqual([{ key_ids: [] }, { key_ids: ['one'] }, undefined])
  })

  it('refuses repeated, disappearing or conflicting pages', async () => {
    await expect(readCatalogPages(1, async () => ({ items: [catalog[0]] }))).rejects.toThrow(/changed/)
    await expect(readCatalogPages(1, async () => ({ items: [], total: 1 }))).rejects.toThrow(/Inconsistent/)
    await expect(readCatalogPages(1, async offset => ({
      items: [catalog[offset]], total: offset + 2,
    }))).rejects.toThrow(/Inconsistent/)
  })

  it('stops on a change of account even on the last page', async () => {
    let calls = 0
    await expect(readCatalogPages(1, async skip => {
      calls++
      client.clearAuth(false, false)
      return { items: [catalog[skip]], total: 1 }
    })).rejects.toMatchObject({ code: 'ERR_CANCELED' })
    expect(calls).toBe(1)
  })
})

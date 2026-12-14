import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getActivePluginCapabilities, getPluginCatalog, listProviderPlugins } from '../providerPlugins'

const client = vi.hoisted(() => ({ get: vi.fn() }))
vi.mock('../client', () => ({ default: client }))

beforeEach(() => { client.get.mockReset() })

describe('provider plugin API', () => {
  it('merges a plugin split across pages using the version offset', async () => {
    const plugin = { id: 'a', active_version: '1.0.0' }
    const v1 = { version: '1.0.0', formats: ['openai:chat'] }
    const v2 = { version: '2.0.0', formats: ['openai:chat', 'claude:messages'] }
    const v3 = { version: '3.0.0', formats: ['claude:messages'] }
    client.get
      .mockResolvedValueOnce({ data: { plugins: [{ ...plugin, versions: [v1, v2] }], total: 3 } })
      .mockResolvedValueOnce({ data: { plugins: [{ ...plugin, versions: [v3] }], total: 3 } })
    expect(await listProviderPlugins()).toEqual([{ ...plugin, versions: [v1, v2, v3] }])
    expect(client.get).toHaveBeenLastCalledWith('/api/admin/provider-plugins', {
      params: { summary: true, limit: 100, offset: 2 },
    })
  })

  it('uses the active capability endpoint without downloading the full plugin list', async () => {
    const active = { active_version: '1', formats: ['gemini:generate_content'] }
    client.get.mockResolvedValueOnce({ data: active })
    expect(await getActivePluginCapabilities('gemini')).toEqual(active)
    expect(client.get).toHaveBeenCalledWith('/api/admin/provider-plugins/gemini/capabilities')
    expect(client.get).toHaveBeenCalledTimes(1)
  })

  it('combines catalog pages and supports responses without a total', async () => {
    const a = { id: 'a', version: '1', formats: [] }
    const b = { id: 'b', version: '1', formats: [] }
    client.get
      .mockResolvedValueOnce({ data: { plugins: [a], total: 2 } })
      .mockResolvedValueOnce({ data: { plugins: [b], total: 2, official_status: 'ready' } })
      .mockResolvedValueOnce({ data: { plugins: [a, b] } })
    expect(await getPluginCatalog()).toEqual({ plugins: [a, b], total: 2, official_status: 'ready' })
    expect(await getPluginCatalog()).toEqual({ plugins: [a, b] })
    expect(client.get).toHaveBeenCalledTimes(3)
  })
})

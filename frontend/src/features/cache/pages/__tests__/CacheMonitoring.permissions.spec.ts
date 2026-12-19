import { createApp, nextTick, reactive, type App } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { translate } from '@/i18n'
import CacheMonitoring from '../CacheMonitoring.vue'

const auth = reactive({ canOperateAdmin: false, user: { id: 'admin' } })
const { get, remove, confirm } = vi.hoisted(() => ({ get: vi.fn(), remove: vi.fn(), confirm: vi.fn() }))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => auth }))
vi.mock('@/api/client', () => ({ default: { get, delete: remove } }))
vi.mock('@/utils/nearViewport', () => ({ observeNearViewportOnce: () => () => {} }))
vi.mock('@/composables/useConfirm', () => ({ useConfirm: () => ({ confirm }) }))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ success: vi.fn(), error: vi.fn() }) }))
vi.mock('@/components/charts/ScatterChart.vue', () => ({ default: { render: () => null } }))

let app: App
let root: HTMLDivElement
const flushButton = () => Array.from(root.querySelectorAll('button'))
  .find(button => button.title === translate('ui.clearAllCaches'))

async function mount(canOperateAdmin: boolean) {
  auth.canOperateAdmin = canOperateAdmin
  auth.user.id = 'admin'
  root = document.createElement('div')
  app = createApp(CacheMonitoring)
  app.mount(root)
  await vi.waitFor(() => expect(root.textContent).toContain('sample-alias'))
}

beforeEach(() => {
  vi.resetAllMocks()
  get.mockImplementation(async (url: string) => ({ data: { data: url.endsWith('/affinities') ? {
    items: [{
      affinity_key: 'sample-user', endpoint_id: 'endpoint', global_model_id: 'model',
      api_format: 'openai', expire_at: Math.floor(Date.now() / 1000) + 60,
    }],
    meta: { total: 1 }, stats: {}, config: {},
  } : {
    available: true,
    categories: [{ key: 'key', name: 'sample-redis', count: 4 }],
    model_mapping: {
      available: true,
      mappings: [{ mapping_name: 'sample-mapping', providers: [] }],
      unmapped: [{ mapping_name: 'sample-alias', status: 'not_found' }],
      provider_model_mappings: [{ provider_id: 'local', global_model_id: 'model', aliases: ['alias'] }],
    },
  } } }))
})

afterEach(() => app.unmount())

describe('cache monitoring permissions', () => {
  it('retains data and search for auditors without allowing clears on either layout', async () => {
    await mount(false)
    expect(root.textContent).toContain('sample-user')
    expect(root.textContent).toContain('sample-redis')
    expect(root.querySelector('#cache-affinity-search')).not.toBeNull()
    expect(flushButton()).toBeUndefined()
    expect(root.querySelectorAll('button svg.lucide-trash-2, button svg.lucide-eraser')).toHaveLength(0)
    const aliasButton = () => Array.from(root.querySelectorAll('button'))
      .find(button => button.textContent?.trim() === 'sample-alias')
    expect(aliasButton()).toBeUndefined()
    auth.canOperateAdmin = true
    await nextTick()
    expect(flushButton()).toBeDefined()
    expect(aliasButton()).toBeDefined()
    expect(root.querySelectorAll('button svg.lucide-trash-2').length).toBeGreaterThan(4)
    auth.canOperateAdmin = false
    await nextTick()
    expect(flushButton()).toBeUndefined()
  })

  it('drops the pending clear if the account changed during confirmation', async () => {
    await mount(true)
    let finish!: (allowed: boolean) => void
    confirm.mockResolvedValueOnce(true)
      .mockImplementationOnce(() => new Promise<boolean>(resolve => { finish = resolve }))
    flushButton()!.click()
    await vi.waitFor(() => expect(confirm).toHaveBeenCalledTimes(2))
    auth.user.id = 'other-admin'
    finish(true)
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(remove).not.toHaveBeenCalled()
  })

  it('allows the same administrator to clear after both confirmations', async () => {
    await mount(true)
    confirm.mockResolvedValue(true)
    remove.mockResolvedValue({ data: { deleted_affinities: 1 } })
    flushButton()!.click()
    await vi.waitFor(() => expect(remove).toHaveBeenCalledTimes(1))
    expect(confirm).toHaveBeenCalledTimes(2)
    expect(remove).toHaveBeenCalledWith('/api/admin/monitoring/cache')
  })
})

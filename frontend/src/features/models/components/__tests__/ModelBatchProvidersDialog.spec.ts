import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import type { GlobalModelResponse } from '@/api/globalModels'
import ModelBatchProvidersDialog from '../ModelBatchProvidersDialog.vue'

const api = vi.hoisted(() => ({
  getProviderOptions: vi.fn(),
  batchAssignToProviders: vi.fn(),
  deleteProviderModelMappings: vi.fn(),
  current: vi.fn(),
  error: vi.fn(),
  saved: vi.fn(),
}))

vi.mock('@/api/client', () => ({ default: { captureSession: () => api.current } }))
vi.mock('@/api/globalModels', () => ({ batchAssignToProviders: api.batchAssignToProviders }))
vi.mock('@/api/endpoints/providers', () => ({ getProviderOptions: api.getProviderOptions }))
vi.mock('@/api/endpoints/models', () => ({ deleteProviderModelMappings: api.deleteProviderModelMappings }))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ success: vi.fn(), error: api.error }) }))
vi.mock('@/components/ui', async () => {
  const { defineComponent, h } = await import('vue')
  return {
    Dialog: defineComponent({
      setup: (_, { slots }) => () => h('section', [slots.default?.(), slots.footer?.()]),
    }),
    Button: 'button', Input: 'input', Badge: 'span',
  }
})

const initial = [{ id: 'a', model_id: 'link-a' }, { id: 'b', model_id: 'link-b' }]
const providers = ['a', 'b', 'c', 'd'].map(id => ({ id, name: id, is_active: true }))
let app: App
let root: HTMLElement

async function settle() {
  await new Promise(resolve => setTimeout(resolve, 0))
  await nextTick()
}

beforeEach(() => {
  vi.resetAllMocks()
  api.getProviderOptions.mockResolvedValue(providers)
  api.current.mockReturnValue(true)
  root = document.createElement('div')
  document.body.appendChild(root)
})

afterEach(() => {
  app.unmount()
  root.remove()
})

async function mount() {
  const open = ref(true)
  const linked = ref(initial)
  const loadingMappings = ref(false)
  app = createApp({
    setup: () => () => h(ModelBatchProvidersDialog, {
      open: open.value,
      model: { id: 'm', display_name: 'Test' } as GlobalModelResponse,
      linkedProviders: linked.value,
      loadingMappings: loadingMappings.value,
      onSaved: api.saved,
      'onUpdate:open': (value: boolean) => { open.value = value },
    }),
  })
  app.mount(root)
  await settle()
  return { open, linked, loadingMappings }
}

function choose(id: string) {
  root.querySelector<HTMLElement>(`[data-testid="provider-option-${  id  }"]`)!.click()
}

async function save() {
  await nextTick()
  const button = Array.from(root.querySelectorAll('button')).find(b => b.textContent?.trim() === '保存')!
  expect(button.disabled).toBe(false)
  button.click()
  await settle()
}

describe('model provider changes', () => {
  it('sends only pending removals and additions after partial results', async () => {
    const { open } = await mount()
    api.deleteProviderModelMappings
      .mockResolvedValueOnce({ success_count: 1, failed: [{ id: 'link-b', error: 'retry b' }] })
      .mockResolvedValueOnce({ success_count: 1, failed: [] })
    api.batchAssignToProviders
      .mockResolvedValueOnce({ success: [{ provider_id: 'c' }], errors: [{ provider_id: 'd', error: 'retry d' }] })
      .mockResolvedValueOnce({ success: [{ provider_id: 'd' }], errors: [] })
    for (const id of ['a', 'b', 'c', 'd']) choose(id)
    await save()
    expect(open.value).toBe(true)
    await save()
    expect(api.deleteProviderModelMappings).toHaveBeenLastCalledWith([{ provider_id: 'b', model_id: 'link-b' }])
    expect(api.batchAssignToProviders).toHaveBeenLastCalledWith('m', { provider_ids: ['d'], create_models: true })
    expect(open.value).toBe(false)
  })

  it('uses the refreshed mapping IDs when the first write loses its response', async () => {
    const { open, linked, loadingMappings } = await mount()
    api.deleteProviderModelMappings.mockRejectedValueOnce(new Error('lost response'))
      .mockResolvedValueOnce({ success_count: 1, failed: [] })
    choose('a')
    choose('b')
    await save()
    expect(api.saved).toHaveBeenCalledTimes(1)
    loadingMappings.value = true
    await settle()
    expect(root.querySelector('[data-testid="provider-option-a"]')).toBeNull()
    linked.value = [{ id: 'b', model_id: 'new-link' }, { id: 'd', model_id: 'unrelated' }]
    loadingMappings.value = false
    await settle()
    await save()
    expect(api.deleteProviderModelMappings).toHaveBeenLastCalledWith([{ provider_id: 'b', model_id: 'new-link' }])
    expect(api.batchAssignToProviders).not.toHaveBeenCalled()
    expect(open.value).toBe(false)
  })

  it('stops between mutations when the account changes', async () => {
    const { open } = await mount()
    api.deleteProviderModelMappings.mockImplementationOnce(async () => {
      api.current.mockReturnValue(false)
      return { success_count: 1, failed: [] }
    })
    choose('a')
    choose('c')
    await save()
    expect(api.batchAssignToProviders).not.toHaveBeenCalled()
    expect(api.saved).not.toHaveBeenCalled()
    expect(open.value).toBe(true)
  })

  it('ignores a late completion after reopening the same model', async () => {
    let finish!: () => void
    api.deleteProviderModelMappings.mockImplementationOnce(() => new Promise(resolve => {
      finish = () => resolve({ success_count: 1, failed: [] })
    }))
    const { open } = await mount()
    choose('a')
    choose('c')
    await save()
    open.value = false
    await nextTick()
    open.value = true
    await settle()
    finish()
    await settle()
    expect(api.batchAssignToProviders).not.toHaveBeenCalled()
    expect(api.saved).not.toHaveBeenCalled()
    expect(open.value).toBe(true)
  })

  it('can recover from a failed options request', async () => {
    api.getProviderOptions.mockRejectedValueOnce(new Error('temporary outage'))
    await mount()
    root.querySelector<HTMLButtonElement>('[role="alert"] button')!.click()
    await settle()
    expect(api.getProviderOptions).toHaveBeenCalledTimes(2)
    expect(root.querySelector('[data-testid="provider-option-d"]')).not.toBeNull()
  })
})

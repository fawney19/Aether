import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import GeminiFilesManagement from '../GeminiFilesManagement.vue'

const mock = vi.hoisted(() => ({
  auth: { isAdmin: true },
  listMappings: vi.fn(),
  getStats: vi.fn(),
  getCapableKeys: vi.fn(),
  uploadFile: vi.fn(),
  toast: vi.fn(),
}))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => mock.auth }))
vi.mock('@/api/client', () => ({ default: { captureSession: () => () => true } }))
vi.mock('@/api/geminiFiles', () => ({ geminiFilesApi: mock }))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ toast: mock.toast }) }))
vi.mock('@/i18n', async importOriginal => ({
  ...await importOriginal<typeof import('@/i18n')>(),
  useI18n: () => ({ t: (key: string) => key }),
}))

function page(name: string) {
  return {
    total: 21,
    items: [{
      id: name, file_name: name, display_name: name, created_at: '2026-01-01T00:00:00Z',
      expires_at: '2026-01-03T00:00:00Z', is_expired: false,
    }],
  }
}

let app: App
let host: HTMLElement

async function settle() {
  await Promise.resolve()
  await nextTick()
  await nextTick()
}

async function mount() {
  app = createApp(GeminiFilesManagement)
  host = document.createElement('div')
  app.mount(host)
  await settle()
}

function button(key: string) {
  return Array.from(host.querySelectorAll('button')).find(b => b.textContent?.includes(key))!
}

describe('GeminiFilesManagement', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.clearAllMocks()
    mock.auth.isAdmin = true
    mock.getStats.mockResolvedValue({ total_mappings: 21, expired_mappings: 1 })
    mock.listMappings.mockResolvedValue(page('first.txt'))
    mock.getCapableKeys.mockResolvedValue([{ id: 'a', name: 'First' }, { id: 'b', name: 'Second' }])
  })

  afterEach(() => {
    app?.unmount()
    vi.useRealTimers()
  })

  it('shows mappings without loading keys or exposing actions to an audit administrator', async () => {
    mock.auth.isAdmin = false
    await mount()
    expect(host.textContent).toContain('first.txt')
    expect(mock.getCapableKeys).not.toHaveBeenCalled()
    expect(host.querySelector('input[type="file"]')).toBeNull()
    expect(host.querySelector('[title="ui.deleteMapping"]')).toBeNull()
    expect(host.textContent).not.toContain('ui.cleanUpExpired')
  })

  it('debounces typing from another page and ignores the previous list response', async () => {
    await mount()
    let finish!: (value: unknown) => void
    mock.listMappings.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    button('userStats.pagination.next').click()
    await settle()
    expect(mock.listMappings).toHaveBeenLastCalledWith(expect.objectContaining({ page: 2 }))
    mock.listMappings.mockResolvedValueOnce(page('recent.txt'))
    const search = host.querySelector<HTMLInputElement>('input[type="text"]')!
    for (const value of ['r', 'recent']) {
      search.value = value
      search.dispatchEvent(new Event('input'))
      await settle()
    }
    expect(mock.listMappings).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(250)
    await settle()
    expect(mock.listMappings).toHaveBeenCalledTimes(3)
    expect(mock.listMappings).toHaveBeenLastCalledWith(expect.objectContaining({ page: 1, search: 'recent' }))
    finish(page('stale.txt'))
    await settle()
    expect(host.textContent).toContain('recent.txt')
    expect(host.textContent).not.toContain('stale.txt')
  })

  it('sends once while busy, keeps failed keys for retry and avoids reloading the key list', async () => {
    await mount()
    mock.uploadFile.mockResolvedValue({
      success_count: 1, fail_count: 1,
      results: [{ key_id: 'a', success: true }, { key_id: 'b', success: false }],
    })
    const input = host.querySelector<HTMLInputElement>('input[type="file"]')!
    const file = new File(['example'], 'demo.txt')
    Object.defineProperty(input, 'files', { value: [file] })
    input.dispatchEvent(new Event('change'))
    input.dispatchEvent(new Event('change'))
    await settle()
    expect(mock.uploadFile).toHaveBeenCalledTimes(1)
    expect(mock.uploadFile).toHaveBeenCalledWith(file, ['a', 'b'])
    expect(mock.getCapableKeys).toHaveBeenCalledTimes(1)
    expect(mock.listMappings).toHaveBeenCalledTimes(2)
    input.dispatchEvent(new Event('change'))
    expect(mock.uploadFile).toHaveBeenLastCalledWith(file, ['b'])
  })
})

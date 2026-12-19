import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, nextTick, reactive, type App } from 'vue'
import MyTasks from '../MyTasks.vue'
import type { PersonalTaskPage } from '@/api/myTasks'

const mocks = vi.hoisted(() => ({ get: vi.fn(), copy: vi.fn() }))
vi.mock('@/api/client', () => ({ default: { get: mocks.get } }))
vi.mock('@/composables/useClipboard', () => ({ useClipboard: () => ({ copyToClipboard: mocks.copy }) }))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => auth }))

const auth = reactive({ user: { id: 'user-1' } })
let app: App
let root: HTMLElement
function results(id: string, more = false): { data: PersonalTaskPage } {
  return {
    data: {
      items: [{
        id, status: 'completed', model: 'test-video', progress_percent: 100,
        created_at: null, updated_at: null, completed_at: null, resolution: '1080p',
        duration_seconds: 5, aspect_ratio: '16:9',
      }],
      page: 1, page_size: 20, has_more: more,
    },
  }
}

function mount() {
  app = createApp(MyTasks)
  app.component('RouterLink', defineComponent({ render: () => null }))
  app.mount(root)
}
beforeEach(() => {
  root = document.createElement('div')
  auth.user.id = 'user-1'
  vi.resetAllMocks()
})
afterEach(() => {
  app.unmount()
  vi.unstubAllGlobals()
})

describe('personal async tasks', () => {
  it('uses only the personal summary endpoint, paginates and resets filters', async () => {
    mocks.get.mockResolvedValueOnce(results('first', true))
      .mockResolvedValueOnce(results('second')).mockResolvedValueOnce(results('filtered'))
    mount()
    await vi.waitFor(() => expect(root.textContent).toContain('first'))
    expect(mocks.get).toHaveBeenCalledWith('/api/users/me/tasks', expect.objectContaining({
      params: { page: 1, page_size: 20 },
    }))
    root.querySelector<HTMLButtonElement>('footer button:last-child')!.click()
    await vi.waitFor(() => expect(root.textContent).toContain('second'))
    expect(mocks.get.mock.calls[1][1].params.page).toBe(2)
    const status = root.querySelector('select')!
    status.value = 'completed'
    status.dispatchEvent(new Event('change'))
    await vi.waitFor(() => expect(root.textContent).toContain('filtered'))
    expect(mocks.get.mock.calls[2][1].params).toMatchObject({ page: 1, status: 'completed' })
    expect(mocks.get.mock.calls.map(call => call[0])).toEqual(Array(3).fill('/api/users/me/tasks'))
    root.querySelector<HTMLButtonElement>('li button')!.click()
    expect(mocks.copy).toHaveBeenCalledWith('filtered')
  })

  it('drops a stale page if the account changes before the response arrives', async () => {
    let complete!: (result: ReturnType<typeof results>) => void
    mocks.get.mockReturnValueOnce(new Promise(resolve => { complete = resolve }))
      .mockResolvedValueOnce(results('new-owner'))
    mount()
    auth.user.id = 'user-2'
    await vi.waitFor(() => expect(root.textContent).toContain('new-owner'))
    expect(mocks.get.mock.calls[0][1].signal.aborted).toBe(true)
    complete(results('old-owner'))
    await Promise.resolve()
    await nextTick()
    expect(root.textContent).not.toContain('old-owner')
  })

  it('can recover from a failed load without showing unrelated admin controls', async () => {
    mocks.get.mockRejectedValueOnce(new Error('failed')).mockResolvedValueOnce(results('restored'))
    mount()
    await vi.waitFor(() => expect(root.querySelector('[role=alert]')).not.toBeNull())
    root.querySelector<HTMLButtonElement>('[role=alert] button')!.click()
    await vi.waitFor(() => expect(root.textContent).toContain('restored'))
    expect(root.querySelector('[role=alert]')).toBeNull()
    expect(root.textContent).not.toContain('取消任务')
  })

  it('loads personal task details on demand without preloading video data', async () => {
    const row = results('task-one')
    mocks.get.mockResolvedValueOnce(row)
      .mockResolvedValueOnce({ data: {
        ...row.data.items[0], request_id: 'req-one', prompt: 'A moving train', has_video: true,
      } })
    mount()
    await vi.waitFor(() => expect(root.textContent).toContain('task-one'))
    expect(mocks.get).toHaveBeenCalledTimes(1)
    root.querySelector<HTMLButtonElement>('li .expand')!.click()
    await vi.waitFor(() => expect(root.textContent).toContain('A moving train'))
    expect(mocks.get.mock.calls[1][0]).toBe('/api/users/me/tasks/task-one')
    expect(root.querySelector('video')).toBeNull()
    expect(mocks.get).toHaveBeenCalledTimes(2)

    const createObjectURL = vi.fn(() => 'blob:task-one')
    const revokeObjectURL = vi.fn()
    vi.stubGlobal('URL', class extends URL {
      static createObjectURL = createObjectURL
      static revokeObjectURL = revokeObjectURL
    })
    const video = new Blob(['media'], { type: 'video/mp4' })
    mocks.get.mockResolvedValueOnce({ data: video })
    root.querySelector<HTMLButtonElement>('.task-detail button:last-of-type')!.click()
    await vi.waitFor(() => expect(root.querySelector('video')?.src).toBe('blob:task-one'))
    expect(mocks.get).toHaveBeenLastCalledWith('/api/users/me/tasks/task-one/video',
      expect.objectContaining({ responseType: 'blob' }))
    expect(createObjectURL).toHaveBeenCalledWith(video)
    expect(revokeObjectURL).not.toHaveBeenCalled()
    root.querySelector<HTMLButtonElement>('li .expand')!.click()
    await nextTick()
    expect(root.textContent).not.toContain('A moving train')
    expect(revokeObjectURL).toHaveBeenCalledWith('blob:task-one')
  })
})

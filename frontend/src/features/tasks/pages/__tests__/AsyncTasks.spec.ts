import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, nextTick, type App } from 'vue'
import AsyncTasks from '../AsyncTasks.vue'

const mocks = vi.hoisted(() => ({
  stats: vi.fn(), list: vi.fn(), cancel: vi.fn(), toast: vi.fn(),
  auth: { canAccessAdmin: true, canOperateAdmin: true },
}))
vi.mock('@/api/asyncTasks', () => ({
  asyncTasksApi: { list: mocks.list, getStats: mocks.stats, cancel: mocks.cancel },
}))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => mocks.auth }))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ toast: mocks.toast }) }))
vi.mock('@/composables/useClipboard', () => ({ useClipboard: () => ({ copyToClipboard: vi.fn() }) }))
vi.mock('@/utils/logger', () => ({ log: { error: vi.fn() } }))
vi.mock('@/features/usage/components/RequestDetailDrawer.vue', () => ({ default: { render: () => null } }))
vi.mock('@/components/ui/drawer/Drawer.vue', () => ({ default: { render: () => null } }))

type Item = { id: string; status: string; cancel_requested?: boolean }
type View = {
  tasks: Item[]
  stats: { total: number } | null
  running: number
  loading: boolean
  failed: boolean
  statsFailed: boolean
  status: string
  pages: { current: number; total: number }
  filter: (status: string, key: string) => void
  reload: () => Promise<void>
  cancel: (task: Item) => Promise<void>
  cancelling: string[]
}
const task = { id: 't1', status: 'running' }
let view: View
let app: App
function mount() {
  app = createApp(AsyncTasks)
  app.provide('aether:tasks', defineComponent({
    props: { model: Object },
    setup(props) {
      return () => {
        view = props.model as View
        return null
      }
    },
  }))
  app.mount(document.createElement('div'))
}

async function settle() {
  await nextTick()
  await Promise.resolve()
  await nextTick()
  await nextTick()
}

beforeEach(() => {
  vi.resetAllMocks()
  mocks.auth.canOperateAdmin = true
  mocks.stats.mockResolvedValue({ total: 28, running_count: 1, by_status: { failed: 4 } })
  mocks.list.mockResolvedValue({ items: [{ ...task }], total: 28 })
  vi.stubGlobal('confirm', vi.fn(() => true))
})
afterEach(() => {
  app?.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('async task console', () => {
  it('keeps gateway totals separate from the filtered count and ignores a late list response', async () => {
    let complete!: (value: unknown) => void
    mocks.list.mockReturnValueOnce(new Promise(resolve => { complete = resolve }))
    mount()
    await settle()
    mocks.list.mockResolvedValueOnce({ items: [{ id: 'error1', status: 'failed' }], total: 4 })
    view.filter('failed', '')
    await settle()
    expect(mocks.list).toHaveBeenLastCalledWith(expect.objectContaining({ status: 'failed', page: 1 }))
    complete({ items: [], total: 0 })
    await settle()
    expect(view.stats?.total).toBe(28)
    expect(view.running).toBe(1)
    expect(view.pages.total).toBe(4)
    expect(view.tasks[0].id).toBe('error1')
    expect(view.failed).toBe(false)
  })

  it('waits for typing to finish and never leaves old matches under the new key', async () => {
    vi.useFakeTimers()
    mount()
    await settle()
    view.filter('all', 'models')
    await settle()
    expect(view.tasks).toEqual([])
    expect(view.loading).toBe(true)
    view.filter('all', 'models.refresh')
    await settle()
    await vi.advanceTimersByTimeAsync(420)
    expect(mocks.list).toHaveBeenCalledTimes(2)
    expect(mocks.list).toHaveBeenLastCalledWith(expect.objectContaining({ task_key: 'models.refresh', page: 1 }))
    expect(view.loading).toBe(false)
  })

  it('allows the list or global totals to recover independently', async () => {
    mocks.list.mockRejectedValueOnce(new Error('list failed'))
    mount()
    await settle()
    expect(view.failed).toBe(true)
    expect(view.statsFailed).toBe(false)
    expect(view.stats?.total).toBe(28)
    mocks.stats.mockRejectedValueOnce(new Error('statistics failed'))
    await view.reload()
    await settle()
    expect(view.statsFailed).toBe(true)
    expect(view.failed).toBe(false)
    expect(view.stats?.total).toBe(28)
    expect(view.tasks).toHaveLength(1)
  })

  it('leaves cancellation unavailable to auditors, completed jobs and pending requests', async () => {
    mount()
    await settle()
    mocks.auth.canOperateAdmin = false
    await view.cancel(task)
    mocks.auth.canOperateAdmin = true
    await view.cancel({ ...task, status: 'succeeded' })
    await view.cancel({ ...task, cancel_requested: true })
    expect(confirm).not.toHaveBeenCalled()
    expect(mocks.cancel).not.toHaveBeenCalled()
  })

  it('submits cancellation once and reports the request without marking the job cancelled', async () => {
    mount()
    await settle()
    let complete!: (value: unknown) => void
    mocks.cancel.mockReturnValueOnce(new Promise(resolve => { complete = resolve }))
    mocks.list.mockResolvedValueOnce({ items: [{ ...task, cancel_requested: true }], total: 28 })
    const pending = view.cancel(task)
    await settle()
    expect(view.cancelling).toEqual(['t1'])
    await view.cancel(task)
    expect(mocks.cancel).toHaveBeenCalledTimes(1)
    complete({ id: 't1', status: 'cancel_requested' })
    await pending
    await settle()
    expect(view.cancelling).toEqual([])
    expect(mocks.toast.mock.calls[0][0].title).toBe('已提交取消请求')
    expect(view.tasks[0]).toMatchObject({ status: 'running', cancel_requested: true })
  })
})

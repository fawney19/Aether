import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick } from 'vue'
import type { AsyncTaskItem } from '@/api/asyncTasks'
import { useTaskDetail } from '../useTaskDetail'

const mocks = vi.hoisted(() => ({
  detail: vi.fn(), video: vi.fn(), toast: vi.fn(),
  create: vi.fn(), revoke: vi.fn(),
}))
vi.mock('@/api/asyncTasks', () => ({
  asyncTasksApi: { getDetail: mocks.detail, getVideoBlob: mocks.video },
}))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ toast: mocks.toast }) }))

vi.mock('@/i18n', async importOriginal => ({
  ...await importOriginal<typeof import('@/i18n')>(),
  useI18n: () => ({ t: (key: string) => key }),
}))

const task = { id: 'a', status: 'running' } as AsyncTaskItem
const proxyUrl = 'https://generativelanguage.googleapis.com/preview'
let scope: ReturnType<typeof effectScope>
let view: ReturnType<typeof useTaskDetail>

beforeEach(() => {
  vi.resetAllMocks()
  vi.useFakeTimers()
  vi.stubGlobal('URL', class extends URL {
    static createObjectURL = mocks.create
    static revokeObjectURL = mocks.revoke
  })
  scope = effectScope()
  view = scope.run(() => useTaskDetail(() => true))!
})

afterEach(() => {
  scope.stop()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

describe('task detail reads', () => {
  it('does not reopen a closed drawer or replace a more recent selection', async () => {
    let done!: (value: unknown) => void
    mocks.detail.mockReturnValueOnce(new Promise(resolve => { done = resolve }))
    const pending = view.openTaskDetail(task)
    const other = { ...task, id: 'b' }
    mocks.detail.mockResolvedValueOnce(other)
    await view.openTaskDetail(other)
    expect(mocks.detail.mock.calls[0][1].aborted).toBe(true)
    done(task)
    await pending
    expect(view.selectedTask.value?.id).toBe('b')
    mocks.detail.mockReturnValueOnce(new Promise(resolve => { done = resolve }))
    const reading = view.openTaskDetail(task)
    view.closeDetail()
    done(task)
    await reading
    expect(view.showDetail.value).toBe(false)
    expect(view.selectedTask.value).toBeNull()
  })

  it('keeps one preview during polling, never overlaps reads and revokes it once on close', async () => {
    const video = { ...task, video_url: proxyUrl, video_urls: [proxyUrl] }
    mocks.detail.mockResolvedValue(video)
    mocks.video.mockResolvedValue(new Blob())
    mocks.create.mockReturnValue('blob:one')
    await view.openTaskDetail(task)
    expect(view.getVideoUrl(task.id, proxyUrl)).toBe('blob:one')
    view.toggleDetailAutoRefresh()
    await nextTick()
    await vi.advanceTimersByTimeAsync(5100)
    expect(mocks.detail).toHaveBeenCalledTimes(3)
    expect(mocks.video).toHaveBeenCalledTimes(1)
    mocks.detail.mockReturnValueOnce(new Promise(() => {}))
    await vi.advanceTimersByTimeAsync(15000)
    expect(mocks.detail).toHaveBeenCalledTimes(4)
    view.closeDetail()
    expect(mocks.detail.mock.calls[3][1].aborted).toBe(true)
    expect(mocks.revoke).toHaveBeenCalledExactlyOnceWith('blob:one')
    await vi.advanceTimersByTimeAsync(5500)
    expect(mocks.detail).toHaveBeenCalledTimes(4)
  })

  it('aborts pending video on scope disposal even if the transport completes later', async () => {
    let done!: (value: Blob) => void
    mocks.detail.mockResolvedValueOnce({ ...task, video_url: proxyUrl })
    mocks.video.mockReturnValueOnce(new Promise(resolve => { done = resolve }))
    await view.openTaskDetail(task)
    scope.stop()
    expect(mocks.video.mock.calls[0][1].aborted).toBe(true)
    done(new Blob())
    await nextTick()
    expect(mocks.create).not.toHaveBeenCalled()
  })
})

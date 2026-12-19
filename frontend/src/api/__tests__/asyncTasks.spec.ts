import { describe, expect, it, vi } from 'vitest'
import { asyncTasksApi } from '../asyncTasks'

const { get, post } = vi.hoisted(() => ({
  get: vi.fn().mockResolvedValue({ data: {} }),
  post: vi.fn().mockResolvedValue({ data: {} }),
}))
vi.mock('@/api/client', () => ({ default: { get, post } }))

describe('admin task paths', () => {
  it('keeps boot task IDs compatible and escapes query and fragment delimiters', async () => {
    const id = 'boot:video.task.poller'
    const signal = new AbortController().signal
    await asyncTasksApi.getDetail(id, signal)
    await asyncTasksApi.getEvents(id, 2, signal)
    await asyncTasksApi.cancel(id)
    expect(get).toHaveBeenCalledWith('/api/admin/tasks/boot:video.task.poller', { signal })
    expect(get).toHaveBeenCalledWith('/api/admin/tasks/boot:video.task.poller/events', {
      params: { page: 2, page_size: 20, include_payload: false }, signal,
    })
    expect(post).toHaveBeenCalledWith('/api/admin/tasks/boot:video.task.poller/cancel')
    await asyncTasksApi.getDetail('job?test#1', signal)
    expect(get).toHaveBeenCalledWith('/api/admin/tasks/job%3Ftest%231', { signal })
  })
})

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import TaskEvents from '../TaskEvents.vue'

const { getEvents } = vi.hoisted(() => ({ getEvents: vi.fn() }))
vi.mock('@/api/asyncTasks', () => ({ asyncTasksApi: { getEvents } }))
vi.mock('@/i18n', async importOriginal => ({
  ...await importOriginal<typeof import('@/i18n')>(),
  useI18n: () => ({ locale: { value: 'en-US' }, t: (key: string) => key }),
}))

const task = ref('first')
let app: App
let root: HTMLElement

function result(page: number, more: boolean, message: string) {
  return {
    page, page_size: 20,
    pagination: { offset: (page - 1) * 20, limit: 20, total: null, has_more: more },
    items: [{
      id: String(page), run_id: task.value, event_type: 'progress', message,
      payload: { hidden: 'unused payload' }, created_at: '2026-02-01T12:00:00Z',
    }],
  }
}

function button(text: string) {
  const match = [...root.querySelectorAll('button')].find(el => el.textContent?.trim() === text)
  if (!match) throw new Error(`Missing button ${text}`)
  return match
}

beforeEach(() => {
  getEvents.mockReset()
  task.value = 'first'
  root = document.createElement('div')
  app = createApp({ render: () => h(TaskEvents, { taskId: task.value, key: task.value }) })
  app.mount(root)
})
afterEach(() => app.unmount())

describe('task event history', () => {
  it('loads only on expansion, retries the failed page and respects the server lookahead', async () => {
    getEvents.mockResolvedValueOnce(result(1, true, 'started'))
      .mockRejectedValueOnce(new Error('network'))
      .mockResolvedValueOnce(result(2, false, 'finished'))
    expect(getEvents).not.toHaveBeenCalled()
    button('Task events').click()
    await vi.waitFor(() => expect(root.textContent).toContain('started'))
    expect(root.textContent).not.toContain('unused payload')
    expect(button('Previous').disabled).toBe(true)
    button('Next').click()
    await vi.waitFor(() => expect(root.querySelector('[role=alert]')).not.toBeNull())
    expect(root.textContent).toContain('started')
    button('Retry').click()
    await vi.waitFor(() => expect(root.textContent).toContain('finished'))
    expect(getEvents.mock.calls.map(args => args[1])).toEqual([1, 2, 2])
    expect(button('Next').disabled).toBe(true)
    expect(root.querySelector('[role=alert]')).toBeNull()
  })

  it('aborts when collapsed or switched and ignores late responses', async () => {
    let resolve!: (result: unknown) => void
    getEvents.mockImplementationOnce(() => new Promise(done => { resolve = done }))
      .mockImplementationOnce(() => new Promise(() => {}))
      .mockResolvedValueOnce(result(1, false, 'new data'))
    button('Task events').click()
    button('Task events').click()
    expect(getEvents.mock.calls[0][2].aborted).toBe(true)
    button('Task events').click()
    task.value = 'second'
    await nextTick()
    expect(getEvents.mock.calls[1][2].aborted).toBe(true)
    expect(button('Task events').getAttribute('aria-expanded')).toBe('false')
    button('Task events').click()
    await vi.waitFor(() => expect(root.textContent).toContain('new data'))
    resolve(result(1, false, 'stale data'))
    await nextTick()
    expect(getEvents.mock.calls[2][0]).toBe('second')
    expect(root.textContent).not.toContain('stale data')
  })
})

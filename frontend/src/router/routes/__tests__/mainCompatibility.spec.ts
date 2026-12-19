import { describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'
import { routes } from '../index'
import { consoleRoutes } from './mainRoutes'

vi.mock('../helpers', () => ({ view: () => ({ render: () => null }) }))

describe('console compatibility with main', () => {
  it.each(consoleRoutes)('keeps %s under the same role boundary', (path, name) => {
    const router = createRouter({ history: createMemoryHistory(), routes })
    const resolved = router.resolve(path)
    expect(resolved.name).toBe(name)
    expect(resolved.meta.requiresAuth).toBe(true)
    expect(!!resolved.meta.requiresAdmin).toBe(path.startsWith('/admin/'))
  })

  it.each([
    ['/admin', '/admin/dashboard'],
    ['/admin/modules/important-notification', '/admin/notification-service'],
    ['/admin/server-chan', '/admin/modules/server-chan'],
    ['/admin/bark', '/admin/modules/bark'],
    ['/admin/video-tasks', '/admin/async-tasks'],
    ['/dashboard/async-tasks', '/dashboard/async-tasks'],
  ])('opens %s without dropping query or fragment', async (path, destination) => {
    const router = createRouter({ history: createMemoryHistory(), routes })
    await router.push(`${path}?source=bookmark#result`)
    expect(router.currentRoute.value.fullPath).toBe(`${destination}?source=bookmark#result`)
  })
})

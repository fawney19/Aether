import { describe, expect, it } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'
import { routes } from '@/router/routes'
import { needsSession } from '@/router/guards/authGuard'

describe('session restoration on navigation', () => {
  const router = createRouter({ history: createMemoryHistory(), routes })

  it.each(['/admin/dashboard', '/dashboard', '/dashboard/async-tasks', '/'])(
    'waits for the session on %s', path => expect(needsSession(router.resolve(path))).toBe(true),
  )

  it.each(['/guide', '/guide/architecture#routing', '/status', '/privacy-policy', '/auth/callback'])(
    'does not start an extra refresh on %s', path => expect(needsSession(router.resolve(path))).toBe(false),
  )
})

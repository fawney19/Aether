import { describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'

import { publicRoutes } from '../public'

vi.mock('../helpers', () => ({ view: () => ({ render: () => null }) }))

describe('retired guide bookmarks', () => {
  it.each(['/guide', '/guide/', '/guide/architecture?tab=examples#routing', '/guide/faq'])(
    'returns %s to the public home without guide parameters',
    async path => {
      const router = createRouter({ history: createMemoryHistory(), routes: publicRoutes })
      await router.push(path)

      expect(router.currentRoute.value).toMatchObject({
        name: 'Home',
        fullPath: '/',
        params: {},
        meta: { requiresAuth: false },
      })
    },
  )
})

import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, type App } from 'vue'
import { createMemoryHistory, createRouter, RouterView } from 'vue-router'
import { createI18n } from '@/i18n'
import HealthMonitor from '../pages/HealthMonitor.vue'

const access = vi.hoisted(() => ({ canAccessAdmin: false, canOperateAdmin: false }))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => access }))
vi.mock('../components/HealthOverview.vue', () => ({
  __esModule: true,
  default: { render: () => h('section', { 'data-view': 'overview' }) },
}))
vi.mock('../components/HealthMonitorView.vue', () => ({
  __esModule: true,
  default: {
    props: { isAdmin: Boolean, canPublish: Boolean },
    setup: (props: { isAdmin: boolean; canPublish: boolean }) => () => h('section', {
      'data-view': 'status', 'data-admin': props.isAdmin, 'data-publish': props.canPublish,
    }),
  },
}))

let app: App
afterEach(() => app?.unmount())

async function mount(url: string, admin: boolean, manage: boolean) {
  access.canAccessAdmin = admin
  access.canOperateAdmin = manage
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/admin/health-monitor', component: HealthMonitor, meta: { requiresAdmin: true } },
      { path: '/dashboard/endpoint-status', component: HealthMonitor },
    ],
  })
  await router.push(url)
  const root = document.createElement('div')
  app = createApp(RouterView)
  app.use(router).use(createI18n()).mount(root)
  return { router, root }
}

describe('health monitor navigation', () => {
  it.each([
    ['/admin/health-monitor', true, true, 'true', 'true'],
    ['/admin/health-monitor', true, false, 'true', 'false'],
    ['/dashboard/endpoint-status', true, true, 'false', 'false'],
    ['/dashboard/endpoint-status', false, false, 'false', 'false'],
  ] as const)('scopes %s to access %s and management %s', async (path, admin, manage, scope, publication) => {
    const { root, router } = await mount(`${path}?view=status&kind=model&offset=10&window=1h&object=o&keep=q`, admin, manage)
    await vi.waitFor(() => expect(root.querySelector('[data-view="status"]')).not.toBeNull())
    const status = root.querySelector<HTMLElement>('[data-view="status"]')!
    expect(status.dataset.admin).toBe(scope)
    expect(status.dataset.publish).toBe(publication)
    expect(root.querySelector('[data-view="overview"]')).toBeNull()
    root.querySelector('nav button')!.dispatchEvent(new MouseEvent('click'))
    await vi.waitFor(() => expect(root.querySelector('[data-view="overview"]')).not.toBeNull())
    expect(router.currentRoute.value.query).toEqual({ keep: 'q' })
    expect(root.querySelector('[data-view="status"]')).toBeNull()
  })

  it('preserves the original default view and opens status on demand', async () => {
    const { root, router } = await mount('/admin/health-monitor?keep=q', true, true)
    await vi.waitFor(() => expect(root.querySelector('[data-view="overview"]')).not.toBeNull())
    expect(root.querySelector('[data-view="status"]')).toBeNull()
    root.querySelectorAll('nav button')[1]!.dispatchEvent(new MouseEvent('click'))
    await vi.waitFor(() => expect(router.currentRoute.value.query).toEqual({ keep: 'q', view: 'status' }))
  })
})

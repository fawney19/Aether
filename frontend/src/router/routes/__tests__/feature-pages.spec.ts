import { readFileSync, readdirSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'
import { adminRoutes } from '../admin'
import { dashboardRoutes } from '../dashboard'

const router = createRouter({
  history: createMemoryHistory(),
  routes: [...adminRoutes, ...dashboardRoutes],
})

describe('authenticated feature pages', () => {
  it.each([
    ['/dashboard', 'Dashboard', false],
    ['/dashboard/daily', 'MyDailyReport', false],
    ['/dashboard/usage', 'MyUsage', false],
    ['/dashboard/wallet', 'WalletCenter', false],
    ['/dashboard/billing', 'BillingPlans', false],
    ['/admin/dashboard', 'AdminDashboard', true],
    ['/admin/daily', 'AdminDailyReport', true],
    ['/admin/pool', 'PoolManagement', true],
    ['/admin/usage', 'Usage', true],
    ['/admin/cost-analysis', 'CostAnalysis', true],
  ] as const)('retains the route, role and lazy loader for %s', (path, name, admin) => {
    const route = router.resolve(path)
    expect(route.name).toBe(name)
    expect(route.meta.requiresAuth).toBe(true)
    expect(Boolean(route.meta.requiresAdmin)).toBe(admin)
    const page = route.matched[route.matched.length - 1]
    expect(page?.components?.default).toEqual(expect.any(Function))
    expect(page?.components?.default).toHaveProperty('prefetch')
    if (path.endsWith('/daily')) {
      expect(page?.props.default).toEqual({ admin })
    }
  })

  it('keeps each authenticated route component in its feature pages directory', () => {
    const root = resolve(process.cwd(), 'src')
    const routed = new Set<string>()
    for (const file of ['admin', 'dashboard']) {
      const source = readFileSync(resolve(root, 'router/routes', `${file}.ts`), 'utf8')
      for (const match of source.matchAll(/import\(['"]@\/(.+?\.vue)['"]\)/g)) {
        if (match[1].startsWith('layouts/')) continue
        expect(match[1]).toMatch(/^features\/[^/]+\/pages\/[^/]+\.vue$/)
        routed.add(match[1])
      }
    }
    const pages = readdirSync(resolve(root, 'features'), { recursive: true })
      .map(file => `features/${file.toString().replaceAll('\\', '/')}`)
      .filter(file => /^features\/[^/]+\/pages\/[^/]+\.vue$/.test(file))
    expect([...routed].sort()).toEqual(pages.sort())
  })
})

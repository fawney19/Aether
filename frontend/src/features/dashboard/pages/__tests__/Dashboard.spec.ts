import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, type App } from 'vue'

import { routeLocationKey, type RouteLocationNormalizedLoaded } from 'vue-router'

import Dashboard from '../Dashboard.vue'

const dashboardApiMocks = vi.hoisted(() => ({
  getStats: vi.fn(),
  getDailyStats: vi.fn(),
}))
const overviewApiMocks = vi.hoisted(() => ({ dashboard: vi.fn(), dashboardTotal: vi.fn(), summary: vi.fn(), dashboardSummary: vi.fn(), dashboardCharts: vi.fn() }))
const announcementApiMocks = vi.hoisted(() => ({ getAnnouncements: vi.fn(), markAsRead: vi.fn() }))

vi.mock('@/api/overview', () => ({ overviewApi: overviewApiMocks }))

const auth = vi.hoisted(() => ({ canAccessAdmin: false, isAdmin: false, isAuditAdmin: false }))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => auth }))

vi.mock('@/api/dashboard', () => ({
  dashboardApi: dashboardApiMocks,
}))

vi.mock('@/api/announcements', () => ({
  announcementApi: announcementApiMocks,
}))

vi.mock('@/features/dashboard/components/summary/DashboardAnnouncements.vue', () => ({
  default: defineComponent({
    setup: () => () => h('aside', { id: 'announcements-section' }, '系统公告'),
  }),
}))

vi.mock('@/components/charts/BarChart.vue', async () => {
  const { defineComponent, h } = await import('vue')
  return { default: defineComponent({ name: 'BarChartStub', setup: () => () => h('div') }) }
})

vi.mock('@/components/charts/DoughnutChart.vue', async () => {
  const { defineComponent, h } = await import('vue')
  return { default: defineComponent({ name: 'DoughnutChartStub', setup: () => () => h('div') }) }
})

vi.mock('@/components/charts/LineChart.vue', async () => {
  const { defineComponent, h } = await import('vue')
  return { default: defineComponent({ name: 'LineChartStub', setup: () => () => h('div') }) }
})

vi.mock('@/components/common', async () => {
  const { defineComponent, h } = await import('vue')
  return {
    TimeRangePicker: defineComponent({
      name: 'TimeRangePickerStub',
      setup() {
        return () => h('div')
      },
    }),
  }
})

vi.mock('@/components/ui', async () => {
  const { defineComponent, h } = await import('vue')
  const passthrough = (name: string, tag = 'div') => defineComponent({
    name,
    setup(_, { slots }) {
      return () => h(tag, slots.default?.())
    },
  })
  return {
    Card: passthrough('CardStub', 'section'),
    Badge: passthrough('BadgeStub', 'span'),
    Button: passthrough('ButtonStub', 'button'),
    Skeleton: defineComponent({ name: 'SkeletonStub', setup: () => () => h('div') }),
    Table: passthrough('TableStub', 'table'),
    TableHeader: passthrough('TableHeaderStub', 'thead'),
    TableBody: passthrough('TableBodyStub', 'tbody'),
    TableRow: passthrough('TableRowStub', 'tr'),
    TableHead: passthrough('TableHeadStub', 'th'),
    TableCell: passthrough('TableCellStub', 'td'),
  }
})

vi.mock('lucide-vue-next', async () => {
  const Icon = defineComponent({
    name: 'IconStub',
    setup() {
      return () => h('span')
    },
  })
  return {
    Users: Icon,
    Activity: Icon,
    TrendingUp: Icon,
    DollarSign: Icon,
    Key: Icon,
    Hash: Icon,
    Zap: Icon,
    Clock: Icon,
    Database: Icon,
    Shuffle: Icon,
    CheckCircle2: Icon,
  }
})

const mountedApps: Array<{ app: App, root: HTMLElement }> = []

function mountDashboard(name = 'Dashboard') {
  const root = document.createElement('div')
  document.body.appendChild(root)
  const app = createApp(Dashboard)
  app.provide(routeLocationKey, { name, query: {} } as RouteLocationNormalizedLoaded)
  app.mount(root)
  mountedApps.push({ app, root })
  return root
}

async function settle() {
  for (let index = 0; index < 8; index += 1) {
    await Promise.resolve()
    await nextTick()
  }
}

beforeEach(() => {
  Object.assign(auth, { canAccessAdmin: false, isAdmin: false, isAuditAdmin: false })
  announcementApiMocks.getAnnouncements.mockReset()
  announcementApiMocks.markAsRead.mockReset()
  overviewApiMocks.dashboard.mockReset()
  overviewApiMocks.dashboardTotal.mockReset()
  overviewApiMocks.summary.mockReset()
  overviewApiMocks.dashboardSummary.mockReset()
  overviewApiMocks.dashboardCharts.mockReset()
  dashboardApiMocks.getStats.mockReset()
  dashboardApiMocks.getDailyStats.mockReset()
  dashboardApiMocks.getDailyStats.mockResolvedValue({
    daily_stats: [],
    model_summary: [],
    period: { start_date: '2026-05-01', end_date: '2026-05-15', days: 15 },
  })
})

afterEach(() => {
  for (const { app, root } of mountedApps.splice(0)) {
    app.unmount()
    root.remove()
  }
  document.body.innerHTML = ''
})

describe('Dashboard ordinary user wallet card', () => {
  it('renders package and wallet balance split from mocked stats', async () => {
    dashboardApiMocks.getStats.mockResolvedValue({
      stats: [
        { name: 'API 密钥', value: '0', subValue: '活跃 0', icon: 'Activity' },
        { name: '本月请求', value: '0', subValue: '今日 0', icon: 'Users' },
        {
          name: '钱包余额',
          value: '$110.00',
          subValue: '套餐额度 $100.00 · 钱包余额 $10.00',
          icon: 'DollarSign',
        },
        { name: '本月 Token', value: '0', subValue: '输入 0 / 输出 0', icon: 'Zap' },
      ],
      today: { requests: 0, tokens: 0, cost: 0 },
      cache_stats: { cache_creation_tokens: 0, cache_read_tokens: 0, total_cache_tokens: 0 },
      token_breakdown: { input: 0, output: 0, cache_creation: 0, cache_read: 0 },
      monthly_cost: 0,
    })

    const root = mountDashboard()
    await settle()

    expect(root.textContent).toContain('$110.00')
    expect(root.textContent).toContain('套餐额度 $100.00 · 钱包余额 $10.00')
    expect(overviewApiMocks.dashboard).not.toHaveBeenCalled()
    expect(overviewApiMocks.dashboardTotal).not.toHaveBeenCalled()
    expect(overviewApiMocks.summary).not.toHaveBeenCalled()
    expect(overviewApiMocks.dashboardSummary).not.toHaveBeenCalled()
    expect(overviewApiMocks.dashboardCharts).not.toHaveBeenCalled()
    expect(root.querySelector('#announcements-section')).not.toBeNull()
    expect(root.querySelector('[role="dialog"]')).toBeNull()
    expect(root.textContent).toContain('系统公告')
    expect(announcementApiMocks.getAnnouncements).not.toHaveBeenCalled()
    expect(announcementApiMocks.markAsRead).not.toHaveBeenCalled()
  })

  it('preserves monthly cache and cost statistics without requesting announcements', async () => {
    dashboardApiMocks.getStats.mockResolvedValue({
      stats: [],
      cache_stats: { cache_creation_tokens: 25, cache_read_tokens: 200, total_cache_tokens: 225, cache_hit_rate: 80 },
      monthly_cost: 12.5,
    })
    const root = mountDashboard()
    await settle()

    expect(root.textContent).toContain('本月统计')
    expect(root.textContent).toContain('缓存命中率')
    expect(root.textContent).toContain('80%')
    expect(root.textContent).toContain('缓存读取')
    expect(root.textContent).toContain('缓存创建')
    expect(root.textContent).toContain('本月费用')
    expect(root.textContent).toContain('$12.50')
    expect(overviewApiMocks.dashboard).not.toHaveBeenCalled()
    expect(announcementApiMocks.getAnnouncements).not.toHaveBeenCalled()
  })
})

describe('Personal dashboard for admins', () => {
  it.each([true, false])('requests personal totals and trends for administrators (full access %s)', async (full) => {
    Object.assign(auth, { canAccessAdmin: true, isAdmin: full, isAuditAdmin: !full })
    dashboardApiMocks.getStats.mockResolvedValue({
      scope: 'personal',
      stats: [{ name: '钱包余额', value: '$17.21', icon: 'DollarSign' }],
    })
    dashboardApiMocks.getDailyStats.mockResolvedValue({
      scope: 'personal', daily_stats: [], model_summary: [],
      period: { start_date: '2026-05-01', end_date: '2026-05-15', days: 15 },
    })
    const root = mountDashboard()
    await settle()
    for (const request of [dashboardApiMocks.getStats, dashboardApiMocks.getDailyStats]) {
      expect(request.mock.calls[0][0]).toMatchObject({ scope: 'personal' })
    }
    expect(root.textContent).toContain('$17.21')
    expect(overviewApiMocks.dashboard).not.toHaveBeenCalled()
  })

  it('keeps site totals from an older gateway out of personal results', async () => {
    Object.assign(auth, { canAccessAdmin: true, isAdmin: true })
    dashboardApiMocks.getStats.mockResolvedValue({
      stats: [{ name: '钱包余额', value: '$63.70', icon: 'DollarSign' }],
    })
    const root = mountDashboard()
    await settle()
    expect(root.textContent).not.toContain('$63.70')
    expect(root.textContent).toMatch(/更新网关|Update the gateway/)
  })
})

describe('Dashboard refresh controls', () => {
  it('does not render or run automatic refresh', async () => {
    vi.useFakeTimers()
    dashboardApiMocks.getStats.mockResolvedValue({ stats: [] })

    try {
      const root = mountDashboard()
      await settle()

      expect(root.textContent).not.toContain('自动刷新')
      expect(dashboardApiMocks.getStats).toHaveBeenCalledTimes(1)
      expect(dashboardApiMocks.getDailyStats).toHaveBeenCalledTimes(1)
      expect(overviewApiMocks.dashboardCharts).not.toHaveBeenCalled()
      expect(announcementApiMocks.getAnnouncements).not.toHaveBeenCalled()
      expect(overviewApiMocks.dashboard).not.toHaveBeenCalled()

      await vi.advanceTimersByTimeAsync(60_000)
      await settle()

      expect(dashboardApiMocks.getStats).toHaveBeenCalledTimes(1)
      expect(dashboardApiMocks.getDailyStats).toHaveBeenCalledTimes(1)
    } finally {
      vi.useRealTimers()
    }
  })
})

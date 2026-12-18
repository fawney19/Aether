import { createApp, h, nextTick } from 'vue'
import { createRouter, createMemoryHistory } from 'vue-router'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setI18nLocale } from '@/i18n'
import { channelFixture, dailyFixture } from '../../__tests__/fixture'
import ReportCenter from '../ReportCenter.vue'

const api = vi.hoisted(() => ({
  daily: vi.fn(), channels: vi.fn(), assign: vi.fn(), setBudget: vi.fn(),
}))
vi.mock('@/api/dailyInsights', () => ({ dailyInsightsApi: api }))
vi.mock('@/components/charts/LineChart.vue', () => ({ default: { render: () => null } }))

let unmount = () => {}
async function render(admin: boolean, view = 'installation', group = 'model') {
  const root = document.createElement('div')
  document.body.appendChild(root)
  const router = createRouter({ history: createMemoryHistory(),
    routes: [{ path: '/:path(.*)', component: { render: () => null } }] })
  await router.replace({ path: admin ? '/admin/daily' : '/dashboard/daily',
    query: { view, group, date: '2026-01-14', timezone: 'Asia/Shanghai' } })
  const app = createApp({ render: () => h(ReportCenter, { admin }) }).use(router)
  app.mount(root)
  unmount = () => { app.unmount(); root.remove() }
  await nextTick()
  await nextTick()
  return { root, router }
}
function clickByName(text: string) {
  const button = Array.from(document.querySelectorAll('button')).find(b => b.textContent?.trim() === text)
  expect(button).toBeDefined()
  button!.click()
}

function updateInput(input: HTMLInputElement, value: string) {
  input.value = value
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

beforeEach(() => {
  vi.resetAllMocks()
  setI18nLocale('en-US')
  api.daily.mockImplementation(async (scope, query, dimension) => dailyFixture(scope, dimension, query.date))
  api.channels.mockResolvedValue(channelFixture())
})
afterEach(() => { unmount(); setI18nLocale('zh-CN') })
describe('Daily insights center', () => {
  it('constrains personal deep links and does not render admin actions', async () => {
    const { root } = await render(false, 'channels', 'provider')
    expect(api.channels).not.toHaveBeenCalled()
    expect(api.daily).toHaveBeenCalledWith('personal', { date: '2026-01-14', timezone: 'Asia/Shanghai' }, 'model', expect.anything())
    expect(root.querySelector('nav')).toBeNull()
    expect(root.querySelectorAll('select[aria-label="Group by"] option')).toHaveLength(2)
    expect(root.querySelector('a[href*="/dashboard/usage"]')?.getAttribute('href')).toContain('model=alpha-4')
    expect(root.textContent).toContain('My account')
    expect(root.textContent).toContain('Debit changes since previous day')
    expect(root.textContent).toContain('+$5.25')
    expect(root.textContent).not.toContain('Set assignment')
  })
  it('changes dimensions and keeps the report date when going back one day', async () => {
    const { root, router } = await render(true)
    const select = root.querySelector<HTMLSelectElement>('select[aria-label="Group by"]')!
    select.value = 'api_key'
    select.dispatchEvent(new Event('change'))
    await vi.waitFor(() => expect(root.textContent).toContain('Set assignment'))
    expect(root.querySelector('a[href*="/admin/usage"]')?.getAttribute('href')).toContain('api_key_id=api_key-0')
    root.querySelector<HTMLButtonElement>('button[aria-label="Previous day"]')!.click()
    await vi.waitFor(() => expect(router.currentRoute.value.query.date).toBe('2026-01-13'))
    expect(api.daily).toHaveBeenLastCalledWith('installation', { date: '2026-01-13', timezone: 'Asia/Shanghai' }, 'api_key', expect.anything())
  })
  it('respects the selected month, preserves budget precision, and retries a failed save', async () => {
    await render(false)
    clickByName('Edit budget')
    await vi.waitFor(() => expect(document.querySelector('#insights-budget input')).not.toBeNull())
    const form = document.querySelector<HTMLFormElement>('#insights-budget')!
    const input = form.querySelector('input')!
    expect(input.value).toBe('500')
    updateInput(input, '0.000000001')
    form.dispatchEvent(new Event('submit', { cancelable: true }))
    await nextTick()
    expect(api.setBudget).not.toHaveBeenCalled()
    expect(form.textContent).toContain('positive amount')
    api.setBudget.mockRejectedValueOnce({ response: { data: { detail: 'Save failed' } } })
    updateInput(input, '150.00000001')
    form.dispatchEvent(new Event('submit', { cancelable: true }))
    await vi.waitFor(() => expect(form.textContent).toContain('Save failed'))
    expect(input.value).toBe('150.00000001')
    form.dispatchEvent(new Event('submit', { cancelable: true }))
    await vi.waitFor(() => expect(api.daily).toHaveBeenCalledTimes(2))
    expect(api.setBudget).toHaveBeenCalledTimes(2)
    expect(api.setBudget).toHaveBeenLastCalledWith('personal', '2026-01', '150.00000001')
  })
  it('clears only the installation budget', async () => {
    await render(true)
    clickByName('Edit budget')
    await vi.waitFor(() => expect(document.querySelector('#insights-budget input')).not.toBeNull())
    clickByName('Clear budget')
    await vi.waitFor(() => expect(api.daily).toHaveBeenCalledTimes(2))
    expect(api.setBudget).toHaveBeenCalledWith('installation', '2026-01', null)
  })
  it('persists trimmed labels by key ID, including an explicit unassignment', async () => {
    await render(true, 'installation', 'api_key')
    clickByName('Set assignment')
    await vi.waitFor(() => expect(document.querySelector('#key-attribution')).not.toBeNull())
    const form = document.querySelector<HTMLFormElement>('#key-attribution')!
    const inputs = form.querySelectorAll('input')
    updateInput(inputs[0], '  R&D  ')
    updateInput(inputs[1], '   ')
    form.dispatchEvent(new Event('submit', { cancelable: true }))
    await vi.waitFor(() => expect(api.daily).toHaveBeenCalledTimes(2))
    expect(api.assign).toHaveBeenCalledWith({ api_key_id: 'api_key-0', department: 'R&D', project: null })
  })
  it('clears billing and ignores slow replies after changing scope', async () => {
    let resolve = (_: unknown) => {}
    api.daily.mockImplementationOnce(() => new Promise(done => { resolve = done }))
    const { root, router } = await render(true)
    await router.replace({ query: { ...router.currentRoute.value.query, view: 'channels' } })
    await vi.waitFor(() => expect(root.textContent).toContain('First attempt success'))
    expect(api.daily.mock.calls[0][3].aborted).toBe(true)
    resolve(dailyFixture())
    await nextTick()
    expect(root.textContent).not.toContain('Monthly budget')
    expect(root.textContent).toContain('Atlas')
    expect(root.textContent).toContain('Atlas → Nova')
    expect(root.textContent).toContain('8 requests')
    expect(root.textContent).toContain('99.5%')
  })
  it('distinguishes pending cost from a zero-cost day and hides incomplete forecasts', async () => {
    const daily = dailyFixture('personal')
    Object.assign(daily.series[13], { complete: false, billable: null, priced: 0, settled: 0 })
    Object.assign(daily.budget, { complete: false, forecast: null, remaining: null, projected_excess: null })
    daily.change = null
    daily.allocation_change = null
    daily.groups = []
    api.daily.mockResolvedValueOnce(daily)
    const { root } = await render(false)
    expect(root.textContent).toContain('Known billable')
    expect(root.textContent).toContain('Forecast paused')
    expect(root.textContent).not.toContain('NaN')
    expect(root.textContent).not.toContain('Debit changes since previous day')
  })
  it('retries failed requests, keeping export disabled until success', async () => {
    api.daily.mockRejectedValueOnce({ response: { data: { detail: 'Report unavailable' } } })
    const { root } = await render(true)
    expect(root.textContent).toContain('Report unavailable')
    const download = Array.from(root.querySelectorAll('button')).find(b => b.textContent?.includes('Export CSV'))
    expect(download?.disabled).toBe(true)
    root.querySelector<HTMLButtonElement>('[role=alert] button')!.click()
    await vi.waitFor(() => expect(download?.disabled).toBe(false))
    expect(root.textContent).toContain('Monthly budget')
  })
})

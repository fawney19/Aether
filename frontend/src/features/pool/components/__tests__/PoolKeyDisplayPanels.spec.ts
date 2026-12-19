import { describe, expect, it } from 'vitest'
import { createApp, defineComponent, h, nextTick, ref } from 'vue'

import PoolKeyQuotaPanel from '@/features/pool/components/PoolKeyQuotaPanel.vue'
import PoolKeyStatsPanel from '@/features/pool/components/PoolKeyStatsPanel.vue'
import { createI18n } from '@/i18n'

describe('pool key display panels', () => {
  it('renders codex cycle stats with stable test hooks', () => {
    const root = document.createElement('div')
    document.body.appendChild(root)
    const app = createApp(PoolKeyStatsPanel, {
      cycle: true,
      cycleGroups: [
        {
          code: '5h',
          label: '5H',
          metrics: [{ key: 'request_count', label: '请求', value: '12', missing: false, numericValue: 12 }],
        },
        {
          code: 'weekly',
          label: '周',
          metrics: [{ key: 'request_count', label: '请求', value: '88', missing: false, numericValue: 88 }],
        },
      ],
      accountMetrics: [],
    })
    app.use(createI18n())
    app.mount(root)

    const stats = root.querySelector('[data-testid="pool-stats-cycle-text"]')
    const requestValue = root.querySelector('[data-testid="pool-stats-cycle-request_count"]')
    expect(stats).toBeTruthy()
    expect(stats?.className).toContain('w-full')
    expect(stats?.className).toContain('max-w-[168px]')
    expect(requestValue?.textContent?.trim()).toBe('12/88')
    expect(requestValue?.previousElementSibling?.textContent?.trim()).toBe('请求')
    expect(requestValue?.parentElement?.className).toContain('justify-between')
    expect(requestValue?.className).toContain('grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]')
    expect(requestValue?.className).toContain('w-[112px]')
    expect(requestValue?.children[0]?.className).toContain('text-right')
    expect(requestValue?.children[1]?.textContent).toBe('/')
    expect(requestValue?.children[2]?.className).toContain('text-left')
    expect(root.querySelectorAll('[data-cycle-stat-part="divider"]')).toHaveLength(3)
    expect(root.querySelector('[data-testid="pool-stats-cycle-small-overlay"]')).toBeNull()
    expect(root.querySelector('[data-testid="pool-stats-cycle-large-base"]')).toBeNull()
    expect(root.textContent).not.toContain('5H')
    expect(root.textContent).not.toContain('周')

    app.unmount()
    root.remove()
  })

  it('renders quota progress rows and fallback quota text', () => {
    const Probe = defineComponent({
      setup() {
        return () => h('div', [
          h(PoolKeyQuotaPanel, {
            items: [{
              label: '5H',
              remainingPercent: 42,
              resetText: '1h 后重置',
              meterText: '42.0%',
              barClass: 'bg-amber-500',
              meterClass: 'text-amber-600',
            }],
          }),
          h(PoolKeyQuotaPanel, {
            items: [],
            accountQuotaText: null,
            fallbackText: '额度未知',
            textClass: 'text-muted-foreground',
            variant: 'mobile',
          }),
        ])
      },
    })

    const root = document.createElement('div')
    document.body.appendChild(root)
    const app = createApp(Probe)
    app.use(createI18n())
    app.mount(root)

    expect(root.querySelector('[data-testid="pool-quota-reset-text"]')?.textContent).toBe('1h 后重置')
    expect(root.querySelector('[data-testid="pool-quota-meter-text"]')?.textContent).toBe('42.0%')
    expect(root.textContent).toContain('额度未知')

    app.unmount()
    root.remove()
  })

  it('renders Antigravity quota summaries with progress tracks', () => {
    const root = document.createElement('div')
    document.body.appendChild(root)
    const app = createApp(PoolKeyQuotaPanel, {
      items: [
        {
          label: 'Gemini Models · 周',
          remainingPercent: 90.6,
          resetText: '1h 后重置',
          meterText: '90.6%–100%',
          barClass: 'bg-emerald-500',
          meterClass: 'text-emerald-600',
        },
        {
          label: 'Claude and GPT models · 周',
          remainingPercent: 100,
          resetText: '1h 后重置',
          meterText: '100%',
          barClass: 'bg-emerald-500',
          meterClass: 'text-emerald-600',
        },
      ],
    })
    app.use(createI18n())
    app.mount(root)

    expect(root.querySelector('[data-testid="pool-quota-rows"]')?.className).toContain('space-y-2')
    expect(Array.from(root.querySelectorAll('[data-testid="pool-quota-period-label"]')).map(node => node.textContent)).toEqual([
      'Gemini Models · 周',
      'Claude and GPT models · 周',
    ])
    expect(Array.from(root.querySelectorAll('[data-testid="pool-quota-meter-text"]')).map(node => node.textContent)).toEqual(['90.6%–100%', '100%'])
    expect(root.querySelectorAll('[data-testid="pool-quota-progress-track"]')).toHaveLength(2)
    expect(Array.from(root.querySelectorAll('[data-testid="pool-quota-reset-text"]')).map(node => node.textContent)).toEqual([
      '1h 后重置',
      '1h 后重置',
    ])

    app.unmount()
    root.remove()
  })

  it.each(['desktop', 'mobile'] as const)('updates quota and reset actions on %s', async variant => {
    const root = document.createElement('div')
    const busy = ref(false)
    const allowed = ref(true)
    const remaining = ref(2)
    let resets = 0
    const app = createApp({
      render: () => h(PoolKeyQuotaPanel, {
        variant,
        items: [{
          label: 'Daily',
          numericOnly: true,
          remainingPercent: 50,
          resetText: 'hidden for numeric rows',
          meterText: String(remaining.value),
          barClass: '',
          meterClass: 'tabular-nums',
        }],
        resetCreditText: 'Credits',
        resetCreditItems: ['First', 'Second'],
        canConsumeResetCredit: allowed.value,
        consumingResetCredit: busy.value,
        onConsumeResetCredit: () => {
          resets += 1
          busy.value = true
        },
      }),
    })
    app.use(createI18n())
    app.mount(root)
    try {
      const button = () => root.querySelector<HTMLButtonElement>('[data-testid="pool-quota-reset-credits"] button')
      const meter = () => root.querySelector('[data-testid="pool-quota-meter-text"]')?.textContent
      expect(root.querySelector('[data-testid="pool-quota-progress-track"]')).toBeNull()
      expect(root.querySelector('[data-testid="pool-quota-reset-text"]')).toBeNull()
      expect(root.textContent).toContain('First · Second')
      expect(meter()).toBe('2')
      button()?.click()
      remaining.value = 1
      await nextTick()
      expect(meter()).toBe('1')
      expect(button()?.disabled).toBe(true)
      button()?.click()
      expect(resets).toBe(1)
      allowed.value = false
      await nextTick()
      expect(button()).toBeNull()
    } finally {
      app.unmount()
    }
  })

  it('renders single-cycle stats as plain text', () => {
    const root = document.createElement('div')
    document.body.appendChild(root)
    const app = createApp(PoolKeyStatsPanel, {
      cycle: true,
      cycleGroups: [{
        code: 'monthly',
        label: '月',
        metrics: [
          { key: 'request_count', label: '请求', value: '31', missing: false, numericValue: 31 },
          { key: 'total_tokens', label: 'Token', value: '38.8K', missing: false, numericValue: 38_800 },
          { key: 'total_cost_usd', label: '费用', value: '$0.077', missing: false, numericValue: 0.077 },
        ],
      }],
      accountMetrics: [],
    })
    app.use(createI18n())
    app.mount(root)

    const requestValue = root.querySelector('[data-testid="pool-stats-cycle-request_count"]')
    expect(requestValue?.textContent?.trim()).toBe('-/31')
    expect(requestValue?.previousElementSibling?.textContent?.trim()).toBe('请求')
    expect(requestValue?.className).toContain('grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]')
    expect(requestValue?.children[0]?.textContent).toBe('-')
    expect(requestValue?.children[1]?.textContent).toBe('/')
    expect(requestValue?.children[1]?.className).toContain('w-1.5')
    expect(requestValue?.children[2]?.textContent).toBe('31')
    expect(requestValue?.children[2]?.className).toContain('text-left')
    expect(root.querySelector('[data-testid="pool-stats-cycle-single-marker"]')).toBeNull()
    expect(root.querySelector('[data-testid="pool-stats-cycle-bar-request_count"]')).toBeNull()
    expect(root.textContent).not.toContain('月')

    app.unmount()
    root.remove()
  })
})

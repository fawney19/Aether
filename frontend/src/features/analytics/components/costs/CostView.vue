<template>
  <div
    v-if="!today.complete || gapDays.length"
    class="rounded-xl border border-amber-500/30 bg-amber-500/5 px-4 py-3 text-sm leading-relaxed text-amber-800 dark:text-amber-200"
    role="status"
  >
    <template v-if="!today.complete">
      {{ t('应计仅展示已知金额。待结算或缺价请求', 'Billable shows known amounts only. Unsettled or unpriced requests') }}
      {{ count(today.requests - today.priced - today.voided) }}.
    </template>
    <template v-if="gapDays.length">
      {{ t('以下日期历史数据不完整，趋势图保留空缺', 'Historical data is incomplete. Gaps are left in the chart') }} · {{ gapDays.join(', ') }}
    </template>
  </div>
  <MetricStrip :items="metrics" />
  <div
    v-if="report.scope === 'personal' && report.change && report.allocation_change?.recharge != null"
    class="flex flex-wrap items-center gap-x-5 gap-y-1 rounded-xl border bg-card px-4 py-3 text-sm tabular-nums"
  >
    <span class="font-medium">{{ t('实扣较前日变化', 'Debit changes since previous day') }}</span>
    <span
      v-for="item in funding"
      :key="item.label"
      class="flex gap-2"
    >
      <span class="text-muted-foreground">{{ item.label }}</span>
      <strong>{{ usd(item.value, true) }}</strong>
    </span>
  </div>
  <div class="grid min-w-0 gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(290px,0.55fr)]">
    <Card class="min-w-0 p-5">
      <div class="mb-5 flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 class="font-medium">
            {{ t('用量与费用趋势', 'Usage and cost') }}
          </h2>
          <p class="mt-1 text-xs text-muted-foreground">
            {{ dates[0] }} – {{ report.date }}
          </p>
        </div>
        <div class="flex flex-wrap gap-1 rounded-lg bg-muted/60 p-1">
          <button
            v-for="item in chartModes"
            :key="item.id"
            type="button"
            :aria-pressed="mode === item.id"
            class="rounded-md px-2.5 py-1 text-xs transition-colors"
            :class="mode === item.id ? 'bg-card font-medium shadow-sm' : 'text-muted-foreground hover:text-foreground'"
            @click="mode = item.id"
          >
            {{ item.label }}
          </button>
        </div>
      </div>
      <ReportChart
        :dates="dates"
        :series="lines"
        :unit="mode === 'cost' || mode === 'unit' ? 'usd' : 'count'"
      />
    </Card>
    <BudgetPanel
      :report="report"
      @refresh="emit('refresh')"
    />
  </div>
  <AttributionPanel
    :report="report"
    @group="v => emit('group', v)"
    @refresh="emit('refresh')"
  />
  <div class="grid min-w-0 gap-4 lg:grid-cols-2">
    <Card
      v-for="panel in details"
      :key="panel.title"
      class="min-w-0 p-5"
    >
      <div class="mb-4 flex flex-wrap items-center justify-between gap-2">
        <h2 class="font-medium">
          {{ panel.title }}
        </h2>
        <span class="text-xs text-muted-foreground">{{ panel.samples }}</span>
      </div>
      <dl class="divide-y text-sm tabular-nums">
        <div
          v-for="[label, value] in panel.rows"
          :key="label"
          class="flex flex-wrap justify-between gap-2 py-2.5"
        >
          <dt class="text-muted-foreground">
            {{ label }}
          </dt>
          <dd class="break-all font-medium">
            {{ value }}
          </dd>
        </div>
      </dl>
      <p class="mt-2 text-xs leading-relaxed text-muted-foreground">
        {{ panel.note }}
      </p>
    </Card>
  </div>
  <div class="flex justify-end">
    <RouterLink
      class="inline-flex items-center gap-1 text-sm font-medium text-primary hover:underline"
      :to="{ path: report.scope === 'personal' ? '/dashboard/usage' : '/admin/usage', query: usageRange(report) }"
    >
      {{ t('查看当天用量明细', 'Inspect daily requests') }} <ArrowUpRight class="size-4" />
    </RouterLink>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import { ArrowUpRight, CircleDollarSign, Coins, Gauge, Activity } from 'lucide-vue-next'
import { Card } from '@/components/ui'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'
import type { DailyReport, Day, Dimension } from '@/api/dailyInsights'
import { count, ms, asNumber, usd, pct, divide, perDayChange, unitPrice, usageRange } from '../../utils/format'
import MetricStrip from '../MetricStrip.vue'
import BudgetPanel from '../budget/BudgetPanel.vue'
import ReportChart from '../charts/ReportChart.vue'
import AttributionPanel from '../attribution/AttributionPanel.vue'

const props = defineProps<{ report: DailyReport }>()
const emit = defineEmits<{ group: [value: Dimension]; refresh: [] }>()
const { t } = useOverviewI18n()
const series = computed(() => props.report.series)
const dates = computed(() => series.value.map(d => d.day))
const gapDays = computed(() => series.value.filter(d => d.history_gap).map(d => d.day))
const today = computed(() => series.value[series.value.length - 1])
const previous = computed(() => series.value[series.value.length - 2])
const week = computed(() => series.value[series.value.length - 8])
const spend = (d: Day) => d.complete ? asNumber(d.billable) : null
const costPerThousand = (d: Day) => d.complete ? unitPrice(d) : null
const funding = computed(() => {
  const change = props.report.allocation_change
  return [
    { label: t('充值余额', 'Recharge'), value: change?.recharge },
    { label: t('套餐抵扣', 'Quota'), value: change?.quota },
    { label: t('赠金', 'Gift'), value: change?.gift },
    { label: t('透支', 'Overdraft'), value: change?.overdraft },
  ].filter(item => item.value != null)
})
const metrics = computed(() => {
  const d = today.value
  const p = previous.value
  const vs = t('较前日', 'Day over day')
  const change = perDayChange(spend(d), spend(p))
  const rate = divide(d.succeeded, d.succeeded + d.failed)
  const personal = props.report.scope === 'personal'
  const fullyAllocated = d.complete && d.allocated === d.settled
  const recharge = {
    label: fullyAllocated ? t('充值余额实扣', 'Recharge debit') : t('已知充值余额实扣', 'Known recharge debit'),
    icon: Coins, value: usd(d.recharge), alert: !fullyAllocated,
    note: fullyAllocated ? `${vs} ${usd(props.report.allocation_change?.recharge, true)}`
      : `${t('已分摊', 'Allocated')} ${count(d.allocated)} / ${count(d.settled)}`,
  }
  return [
    { label: d.complete ? t('当日应计', 'Daily billable') : t('已知应计', 'Known billable'),
      value: usd(d.billable), icon: CircleDollarSign,
      note: `${vs} ${usd(props.report.change?.delta, true)}${change != null ? ` · ${pct(change, true)}` : ''}`, alert: !d.complete },
    personal ? recharge : { label: t('每千次请求', 'Cost per 1k requests'), value: usd(costPerThousand(d)), icon: Coins,
      note: `${vs} ${pct(perDayChange(costPerThousand(d), costPerThousand(p)), true)}` },
    { label: t('请求量', 'Requests'), icon: Activity, value: count(d.requests),
      note: `${t('成功率', 'Success')} ${pct(rate)} · ${t('失败', 'Failed')} ${count(d.failed)}` },
    { label: t('首字节 P95', 'First byte P95'), value: ms(props.report.first_byte_p95_ms), icon: Gauge,
      note: `${t('响应 P95', 'Response P95')} ${ms(props.report.latency_p95_ms)}` },
  ]
})

const chartModes = computed(() => [
  { id: 'cost', label: t('费用', 'Cost') }, { id: 'requests', label: t('请求', 'Requests') },
  { id: 'tokens', label: 'Tokens' }, { id: 'unit', label: t('每千次', 'Per 1k') },
] as const)
const mode = ref<'cost' | 'requests' | 'tokens' | 'unit'>('cost')
const lines = computed(() => {
  function line(label: string, value: (d: Day) => number | null) {
    return { label, values: series.value.map(d => d.history_gap ? null : value(d)) }
  }
  switch (mode.value) {
    case 'requests': return [line(t('请求量', 'Requests'), d => d.requests), line(t('失败', 'Failed'), d => d.failed)]
    case 'tokens': return [line(t('输入', 'Input'), d => d.input_tokens), line(t('输出', 'Output'), d => d.output_tokens)]
    case 'unit': return [line(t('每千次请求成本', 'Cost per 1k requests'), costPerThousand)]
    default: return [
      line(t('应计', 'Billable'), spend),
      line(t('充值余额实扣', 'Recharge debit'), d => d.complete && d.allocated === d.settled ? asNumber(d.recharge) : null),
    ]
  }
})
const details = computed(() => {
  const d = today.value
  return [
    {
      title: t('结算构成', 'Settlement breakdown'),
      samples: `${t('已分摊 / 已结算', 'Allocated / settled')}  ${count(d.allocated)} / ${count(d.settled)}`,
      rows: [
        [t('基础计价', 'Rated amount'), usd(d.rated)],
        [t('应计费用', 'Billable amount'), usd(d.billable)],
        [t('较上周同日', 'Same day last week'), pct(perDayChange(spend(d), spend(week.value)), true)],
        [t('套餐抵扣', 'Quota coverage'), usd(d.quota)],
        [t('赠金实扣', 'Gift debit'), usd(d.gift)],
        [t('充值余额实扣', 'Recharge debit'), usd(d.recharge)],
        [t('透支金额', 'Overdraft'), usd(d.overdraft)],
      ],
      note: d.allocated < d.settled
        ? t('部分历史结算缺少分摊记录，抵扣和实扣只汇总已知明细。', 'Some payments lack allocation details. Only known allocations are shown.')
        : t('应计取自结算时的客户价格。套餐、赠金和充值余额分别列出，预算按应计计算。', 'Budget uses the billable amount at settlement. Quota, gift and recharge debits show how it was covered.'),
    },
    {
      title: t('用量与响应', 'Usage and latency'),
      samples: `${t('有用量记录 / 请求', 'Measured / requests')}  ${count(d.measured)} / ${count(d.requests)}`,
      rows: [
        [t('输入 / 输出 Tokens', 'Input / output tokens'), `${count(d.input_tokens)} / ${count(d.output_tokens)}`],
        [t('总 Tokens', 'Total tokens'), count(d.total_tokens)],
        [t('每千次请求成本', 'Cost per 1k requests'), usd(costPerThousand(d))],
        [t('缓存读取 / 写入 Tokens', 'Cache read / write tokens'), `${count(d.cache_read_tokens)} / ${count(d.cache_write_tokens)}`],
        [t('缓存读取 / 写入费用', 'Cache read / write cost'), `${usd(d.cache_read)} / ${usd(d.cache_write)}`],
        [t('成功 / 失败 / 取消', 'Successful / failed / cancelled'), [d.succeeded, d.failed, d.cancelled].map(count).join(' / ')],
        [t('平均首字节 / 样本', 'Mean first byte / samples'), `${ms(divide(d.first_byte_sum_ms, d.first_byte_samples))} / ${count(d.first_byte_samples)}`],
        [t('平均响应 / 样本', 'Mean response / samples'), `${ms(divide(d.response_sum_ms, d.response_samples))} / ${count(d.response_samples)}`],
      ],
      note: t('成功率只统计已成功和已失败的请求。延迟仅统计有采样的请求。', 'Success rate covers completed and failed requests. Latency uses measured samples.'),
    },
  ]
})
</script>

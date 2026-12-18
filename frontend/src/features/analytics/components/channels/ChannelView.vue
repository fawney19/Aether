<template>
  <p
    v-if="today.missing_trace || report.gaps.length"
    role="status"
    class="rounded-xl border border-amber-500/30 bg-amber-500/5 px-4 py-3 text-sm text-amber-800 dark:text-amber-200"
  >
    <template v-if="today.missing_trace">
      {{ count(today.missing_trace) }} {{ t('个请求缺少尝试轨迹。它们只参与最终结果和有记录的成本统计。', 'requests have no trace. They contribute to final outcomes and recorded costs only.') }}
    </template>
    <template v-if="report.gaps.length">
      {{ t('历史数据有缺口', 'Historical gaps') }} · {{ report.gaps.join(', ') }}
    </template>
  </p>
  <MetricStrip :items="metrics" />
  <Card
    v-if="report.recoveries.length"
    class="min-w-0 p-5"
  >
    <div class="flex flex-wrap items-baseline justify-between gap-2">
      <h2 class="font-medium">
        {{ t('哪些渠道挽回了请求', 'Where retries succeeded') }}
      </h2>
      <span class="text-xs text-muted-foreground">{{ t('首试失败渠道 → 首个重试成功渠道', 'Failed first attempt → First successful retry') }}</span>
    </div>
    <div
      v-for="route in visibleRoutes"
      :key="JSON.stringify([route.from_id, route.to_id])"
      class="mt-3 grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 text-sm sm:grid-cols-[minmax(0,2fr)_minmax(0,3fr)_auto]"
    >
      <span class="break-words">
        {{ route.from_name || route.from_id || unknown }} → {{ route.to_name || route.to_id || unknown }}
      </span>
      <div
        class="hidden h-1.5 overflow-hidden rounded-full bg-muted sm:block"
        aria-hidden="true"
      >
        <div
          class="h-full rounded-full bg-teal-600 dark:bg-teal-400"
          :style="{ width: pct(divide(route.requests, today.recovered)) }"
        />
      </div>
      <span class="text-right tabular-nums">{{ count(route.requests) }} {{ t('次', 'requests') }} · {{ pct(divide(route.requests, today.recovered)) }}</span>
    </div>
    <p class="mt-2 text-xs leading-relaxed text-muted-foreground">
      {{ t('占当日挽回请求的比例。每个请求只记一次，包含同渠道重试。', 'Share of all recovered requests for the day. Each request counts once, including same-provider retries.') }}
      <span v-if="remainingRecoveries > 0">{{ t('其他路径', 'Other paths') }} · {{ count(remainingRecoveries) }}</span>
    </p>
    <Button
      v-if="report.recoveries.length > 3"
      class="mt-2"
      size="sm"
      variant="ghost"
      @click="showRoutes = !showRoutes"
    >
      {{ showRoutes ? t('收起', 'Show less') : t('查看更多', 'Show more') }}
    </Button>
  </Card>
  <Card class="min-w-0 p-5">
    <div class="mb-5 flex flex-wrap items-start justify-between gap-3">
      <div>
        <h2 class="font-medium">
          {{ t('七日渠道趋势', 'Channel trends · 7 days') }}
        </h2>
        <p class="mt-1 text-xs text-muted-foreground">
          {{ report.series[0].day }} – {{ report.date }}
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
      :dates="report.series.map(d => d.day)"
      :series="lines"
      :unit="mode === 'success' ? 'percent' : mode === 'cost' ? 'usd' : mode === 'latency' ? 'ms' : 'count'"
    />
    <p
      v-if="mode === 'cost'"
      class="mt-3 text-xs text-muted-foreground"
    >
      {{ costNote }}
    </p>
  </Card>
  <Card class="min-w-0 p-5">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h2 class="font-medium">
        {{ t('渠道明细', 'By channel') }}
      </h2>
      <div class="inline-flex gap-1 rounded-lg bg-muted/60 p-1">
        <button
          v-for="item in sections"
          :key="item.id"
          type="button"
          :aria-pressed="tab === item.id"
          class="rounded-md px-2.5 py-1 text-xs"
          :class="tab === item.id ? 'bg-card font-medium shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          @click="tab = item.id"
        >
          {{ item.label }}
        </button>
      </div>
    </div>
    <p class="mb-4 mt-3 max-w-4xl text-xs leading-relaxed text-muted-foreground">
      {{ explanation }}
    </p>
    <p
      v-if="!rows.length"
      class="py-8 text-center text-sm text-muted-foreground"
    >
      {{ t('当天没有渠道记录', 'No channel records on this day') }}
    </p>
    <ReportTable
      v-else
      v-slot="{ row }"
      :title="t('渠道', 'Channel')"
      :rows="visible"
      :columns="columns"
      :row-key="row => JSON.stringify(row.provider_id)"
    >
      {{ row.label || row.provider_id || unknown }}
    </ReportTable>
    <Button
      v-if="rows.length > 12"
      class="mt-2"
      size="sm"
      variant="ghost"
      @click="expanded = !expanded"
    >
      {{ expanded ? t('收起', 'Collapse') : t('显示全部', 'Show all') + ' (' + count(rows.length) + ')' }}
    </Button>
  </Card>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import { CheckCheck, CircleDollarSign, Route, RotateCcw } from 'lucide-vue-next'
import { Button, Card } from '@/components/ui'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'
import type { ChannelReport, Channel } from '@/api/dailyInsights'
import ReportTable from '../ReportTable.vue'
import { type ReportColumn, count, ms, asNumber, usd, pct, divide, terminalRate } from '../../utils/format'
import MetricStrip from '../MetricStrip.vue'
import ReportChart from '../charts/ReportChart.vue'

const props = defineProps<{ report: ChannelReport }>()
const { t } = useOverviewI18n()
const today = computed(() => props.report.series[props.report.series.length - 1])
const showRoutes = ref(false)
const visibleRoutes = computed(() => props.report.recoveries.slice(0, showRoutes.value ? undefined : 3))
const remainingRecoveries = computed(() => today.value.recovered - visibleRoutes.value.reduce((sum, row) => sum + row.requests, 0))
const unknown = computed(() => t('未知渠道', 'Unknown provider'))
const previous = computed(() => props.report.series[props.report.series.length - 2])
const prior = computed(() => new Map(props.report.providers.filter(p => p.day === previous.value.day).map(p => [p.provider_id, p])))
const firstRate = (d?: Channel) => d ? divide(d.first_success, d.first_attempts) : null
function pointChange(current: number | null, before: number | null) {
  if (current == null || before == null || props.report.gaps.some(day => day === today.value.day || day === previous.value.day)) return '—'
  const n = Number(((current - before) * 100).toFixed(2))
  return `${(n > 0 ? '+' : '') + n} pp`
}
const metrics = computed(() => {
  const d = today.value
  const p = previous.value
  return [
    { label: t('首次成功率', 'First attempt success'), icon: Route, value: pct(firstRate(d)),
      note: `${count(d.first_success)} / ${count(d.first_attempts)} · ${pointChange(firstRate(d), firstRate(p))}` },
    { label: t('最终成功率', 'Final success'), icon: CheckCheck, value: pct(terminalRate(d)),
      note: `${count(d.final_success)} / ${count(d.final_success + d.final_failed)} · ${pointChange(terminalRate(d), terminalRate(p))}` },
    { label: t('重试挽回', 'Recovered requests'), icon: RotateCcw, value: count(d.recovered),
      note: `${t('重试请求', 'Retried')} ${count(d.retried)} · ${t('最终失败', 'Final failures')} ${count(d.final_failed)}` },
    { label: t('已记录上游成本', 'Recorded upstream cost'), icon: CircleDollarSign, value: usd(d.upstream_cost),
      note: `${t('有成本记录', 'Cost samples')} ${count(d.cost_samples)} / ${count(d.final_requests)}`,
      alert: d.cost_samples < d.final_requests },
  ]
})
const mode = ref<'success' | 'errors' | 'latency' | 'cost'>('success')
const chartModes = computed(() => [
  { id: 'success', label: t('成功率', 'Success') }, { id: 'errors', label: t('异常', 'Errors') },
  { id: 'latency', label: t('延迟', 'Latency') }, { id: 'cost', label: t('上游成本', 'Cost') },
] as const)
const lines = computed(() => {
  function line(label: string, value: (d: Channel) => number | null) {
    return { label, values: props.report.series.map(d => props.report.gaps.includes(d.day) ? null : value(d)) }
  }
  switch (mode.value) {
    case 'errors': return [line('HTTP 429', d => d.rate_limited), line('HTTP 5xx', d => d.upstream_errors)]
    case 'latency': return [line(t('尝试 P95', 'Attempt P95'), d => d.latency_p95_ms), line(t('首字节 P95', 'First byte P95'), d => d.first_byte_p95_ms)]
    case 'cost': return [line(t('已记录上游成本', 'Recorded upstream cost'), d => asNumber(d.upstream_cost))]
    default: return [line(t('首次成功率', 'First attempt'), firstRate), line(t('最终成功率', 'Final success'), terminalRate)]
  }
})
const tab = ref<'outcomes' | 'attempts' | 'cost'>('outcomes')
const sections = computed(() => [
  { id: 'outcomes', label: t('请求结果', 'Outcomes') },
  { id: 'attempts', label: t('尝试质量', 'Attempts') }, { id: 'cost', label: t('成本与延迟', 'Cost') },
] as const)
const expanded = ref(false)
const rows = computed(() => props.report.providers.filter(p => p.day === today.value.day &&
  (tab.value === 'attempts' ? p.attempts : tab.value === 'cost' ? p.final_requests : p.first_attempts + p.missing_trace))
  .sort((a, b) => tab.value === 'attempts' ? b.attempts - a.attempts : tab.value === 'cost'
    ? Number(b.upstream_cost) - Number(a.upstream_cost) : b.first_attempts - a.first_attempts))
const visible = computed(() => rows.value.slice(0, expanded.value ? undefined : 12))
const costNote = computed(() => t(
  '按最终处理渠道汇总有结算记录的上游成本。每笔请求最多计一次，未记录的重试开销无法估算。',
  'Costs use the final provider and at most one recorded cost per request. Unrecorded retry charges are unknown.',
))
const explanation = computed(() => tab.value === 'cost' ? costNote.value : tab.value === 'attempts'
  ? t('按实际执行渠道统计每次上游尝试，包括重试。只统计有延迟记录的样本。', 'Each attempt belongs to its executing provider, including retries. Latency uses measured samples.')
  : t('按首次尝试渠道归属。首次成功率以有轨迹的请求为分母，变化以百分点表示。最终成功率排除取消和未结束请求。首次失败后重试成功计为挽回。', 'Grouped by first provider. First success uses traced requests. Changes are in percentage points. Final rates exclude cancellations and unfinished requests. Recovery requires a failed first attempt and a successful retry.'))
const columns = computed<ReportColumn<Channel>[]>(() => {
  if (tab.value === 'attempts') return [
    { label: t('实际尝试', 'Attempts'), display: row => count(row.attempts), primary: true },
    { label: t('成功', 'Success'), display: row => count(row.attempt_success) },
    { label: t('失败', 'Failed'), display: row => count(row.attempts_failed) },
    { label: '429', display: row => count(row.rate_limited) },
    { label: '5xx', display: row => count(row.upstream_errors) },
    { label: t('尝试 P95', 'Attempt P95'), display: row => ms(row.latency_p95_ms) },
    { label: t('延迟样本', 'Samples'), display: row => count(row.latency_samples) },
  ]
  if (tab.value === 'cost') return [
    { label: t('最终请求', 'Requests'), display: row => count(row.final_requests) },
    { label: t('首字节 P95', 'First byte P95'), display: row => ms(row.first_byte_p95_ms) },
    { label: t('首字节样本', 'Samples'), display: row => count(row.first_byte_samples) },
    { label: t('成本样本', 'Priced'), display: row => count(row.cost_samples) },
    { label: t('覆盖率', 'Coverage'), display: row => pct(divide(row.cost_samples, row.final_requests)) },
    { label: t('上游成本', 'Cost'), display: row => usd(row.upstream_cost), primary: true },
    { label: t('样本均价', 'Per sample'), display: row => usd(divide(asNumber(row.upstream_cost), row.cost_samples)) },
  ]
  return [
    { label: t('首次尝试', 'First attempts'), display: row => count(row.first_attempts) },
    { label: t('首次成功率', 'First success'), display: row => pct(firstRate(row)) },
    { label: t('较前日', 'Daily change'), display: row => pointChange(firstRate(row), firstRate(prior.value.get(row.provider_id))) },
    { label: t('重试请求', 'Retried'), display: row => count(row.retried) },
    { label: t('挽回', 'Recovered'), display: row => count(row.recovered) },
    { label: t('最终失败', 'Failed'), display: row => count(row.final_failed) },
    { label: t('最终成功率', 'Final success'), display: row => pct(terminalRate(row)), primary: true },
  ]
})
</script>

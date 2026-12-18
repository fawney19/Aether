<template>
  <figure class="min-w-0">
    <div
      class="h-56"
      role="img"
      :aria-label="summary"
    >
      <LineChart
        v-if="hasData"
        :data="data"
        :options="options"
      />
      <div
        v-else
        class="flex h-full items-center justify-center text-sm text-muted-foreground"
      >
        {{ t('这个时段没有完整样本', 'No complete samples in this period') }}
      </div>
    </div>
    <details class="mt-3 text-xs">
      <summary class="w-fit cursor-pointer rounded text-muted-foreground">
        {{ t('查看每日数据', 'Show daily values') }}
      </summary>
      <div class="mt-2 overflow-auto">
        <table class="w-full text-right tabular-nums">
          <thead>
            <tr>
              <th class="py-2 text-left">
                {{ t('日期', 'Date') }}
              </th>
              <th
                v-for="item in series"
                :key="item.label"
                class="pl-3"
              >
                {{ item.label }}
              </th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="(date, i) in dates"
              :key="date"
              class="border-t"
            >
              <td class="py-2 text-left">
                {{ date }}
              </td>
              <td
                v-for="item in series"
                :key="item.label"
                class="pl-3"
              >
                {{ display(item.values[i] ?? null) }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </details>
  </figure>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import type { ChartData, ChartOptions } from 'chart.js'
import LineChart from '@/components/charts/LineChart.vue'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'
import { pct, usd, count, ms } from '../../utils/format'

const props = defineProps<{
  dates: string[]
  series: { label: string; values: (number | null)[] }[]
  unit: 'usd' | 'percent' | 'count' | 'ms'
}>()
const { t } = useOverviewI18n()
function display(n: number | null) {
  if (props.unit === 'usd') return usd(n)
  if (props.unit === 'percent') return pct(n)
  if (props.unit === 'ms') return ms(n)
  return count(n)
}
const hasData = computed(() => props.series.some(s => s.values.some(v => v != null)))
const summary = computed(() => props.series.map(s => `${s.label} · ${display(s.values[s.values.length - 1] ?? null)}`).join(' / '))
const data = computed<ChartData<'line'>>(() => ({
  labels: props.dates.map(d => d.slice(5).replace('-', '/')),
  datasets: props.series.map((item, i) => {
    const color = ['#0d9488', '#c7783e', '#8884d8'][i]
    return {
      label: item.label, data: item.values, borderColor: color, backgroundColor: color,
      borderWidth: i === 0 ? 2.5 : 2, borderDash: i === 1 ? [5, 4] : [],
      pointRadius: props.dates.length <= 14 ? 2.5 : 1.5, pointHitRadius: 9, tension: 0.15,
      pointStyle: i === 1 ? 'rectRot' : 'circle', spanGaps: false,
    }
  }),
}))
const options = computed<ChartOptions<'line'>>(() => ({
  responsive: true, maintainAspectRatio: false, animation: false,
  interaction: { mode: 'index', intersect: false },
  scales: {
    x: { grid: { display: false }, ticks: { maxRotation: 0, maxTicksLimit: 7, font: { size: 11 } } },
    y: {
      beginAtZero: props.unit !== 'percent', suggestedMax: props.unit === 'percent' ? 1 : undefined,
      grid: { color: 'rgba(148, 145, 139, 0.15)' },
      ticks: { maxTicksLimit: 6, callback: tick => display(Number(tick)), font: { size: 11 } },
    },
  },
  plugins: {
    legend: { position: 'bottom', display: props.series.length > 1, labels: { usePointStyle: true, boxWidth: 6, boxHeight: 6, padding: 20 } },
    tooltip: { callbacks: { label: item => `${item.dataset.label}  ${display(item.parsed.y)}` } },
  },
}))
</script>

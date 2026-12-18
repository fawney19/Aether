<template>
  <main class="min-w-0 space-y-5 px-4 pb-8 sm:px-6 lg:px-0">
    <header class="flex flex-wrap items-start justify-between gap-4">
      <div>
        <h1 class="text-2xl font-semibold tracking-tight">
          {{ t('每日洞察', 'Daily insights') }}
        </h1>
        <div class="mt-1 flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
          <span>{{ scopeLabel }}</span>
          <span>·</span>
          <select
            class="max-w-40 cursor-pointer bg-transparent hover:text-foreground"
            :value="timezone"
            :aria-label="t('报表时区', 'Report time zone')"
            @change="onZone"
          >
            <option
              v-for="zone in timezones"
              :key="zone"
              :value="zone"
            >
              {{ zone }}
            </option>
          </select>
          <span>· USD</span>
          <span v-if="report">{{ t('更新于', 'Updated') }} {{ timestamp }}</span>
        </div>
      </div>
      <div class="flex max-w-full flex-wrap items-center gap-2">
        <div class="inline-flex items-center rounded-lg border bg-card">
          <Button
            variant="ghost"
            size="sm"
            :aria-label="t('前一天', 'Previous day')"
            :disabled="day <= '1971-01-01'"
            @click="navigate({ date: shiftDate(day, -1) })"
          >
            <ChevronLeft class="size-4" />
          </Button>
          <input
            type="date"
            min="1971-01-01"
            :max="maxDate"
            :value="day"
            class="h-9 min-w-0 bg-transparent px-1 text-sm tabular-nums"
            :aria-label="t('日报日期', 'Report date')"
            @change="onDate"
          >
          <Button
            variant="ghost"
            size="sm"
            :aria-label="t('后一天', 'Next day')"
            :disabled="day >= maxDate"
            @click="navigate({ date: shiftDate(day, 1) })"
          >
            <ChevronRight class="size-4" />
          </Button>
        </div>
        <Button
          size="sm"
          variant="outline"
          :disabled="loading"
          :aria-label="t('刷新', 'Refresh')"
          @click="refresh"
        >
          <RefreshCw
            class="size-4"
            :class="[loading && 'animate-spin']"
          />
        </Button>
        <Button
          size="sm"
          variant="outline"
          :disabled="!report || loading || !!error"
          @click="report && downloadReport(report, t)"
        >
          <Download class="size-4" /><span class="sr-only sm:not-sr-only sm:ml-1.5">{{ t('导出 CSV', 'Export CSV') }}</span>
        </Button>
      </div>
    </header>

    <nav
      v-if="admin"
      class="flex flex-wrap gap-x-5 border-b"
      :aria-label="t('报表范围', 'Report scope')"
    >
      <button
        v-for="tab in tabs"
        :key="tab.view"
        type="button"
        class="-mb-px border-b-2 py-2.5 text-sm transition-colors"
        :class="tab.view === view ? 'border-primary font-medium text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'"
        :aria-pressed="tab.view === view"
        @click="navigate({ view: tab.view, group: undefined })"
      >
        {{ tab.label }}
      </button>
    </nav>
    <OverviewStatus
      :error="error"
      :loading="loading && !report"
      @retry="refresh"
    />
    <template v-if="report">
      <CostView
        v-if="'budget' in report"
        :key="view"
        :report="report"
        @group="group => navigate({ group })"
        @refresh="refresh"
      />
      <ChannelView
        v-else
        :report="report"
      />
    </template>
  </main>
</template>

<script setup lang="ts">
import { computed, ref, onMounted, onUnmounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { Download, RefreshCw, ChevronLeft, ChevronRight } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { dailyInsightsApi, type View, type Dimension, type DailyReport, type ChannelReport } from '@/api/dailyInsights'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'
import { useOverviewRequest } from '@/composables/reporting/useOverviewRequest'
import { browserTimezone, isTimezone } from '@/utils/dateRange'
import { queryString } from '@/utils/reporting/query'
import OverviewStatus from '@/components/reporting/OverviewStatus.vue'
import { isClosedDay, lastClosedDay, shiftDate } from '../utils/format'
import { downloadReport } from '../utils/export'
import CostView from '../components/costs/CostView.vue'
import ChannelView from '../components/channels/ChannelView.vue'

const props = defineProps<{ admin: boolean }>()
const { t } = useOverviewI18n()
const route = useRoute()
const router = useRouter()
const view = computed<View>(() => {
  if (!props.admin) return 'personal'
  const picked = queryString(route.query, 'view')
  return picked === 'channels' || picked === 'personal' ? picked : 'installation'
})
const tabs = computed<{ view: View; label: string }[]>(() => [
  { view: 'installation', label: t('企业预算', 'Organization') },
  { view: 'personal', label: t('个人账单', 'My bill') },
  { view: 'channels', label: t('渠道运营', 'Channels') },
])
const scopeLabel = computed(() => view.value === 'personal'
  ? t('我的账户', 'My account') : view.value === 'channels'
    ? t('全站渠道', 'All channels') : t('全站 · 含独立余额 Key', 'Installation · Includes standalone keys'))
const timezone = computed(() => {
  const zone = queryString(route.query, 'timezone')
  return zone && isTimezone(zone) ? zone : browserTimezone()
})
const clock = ref(new Date())
const updateClock = () => { clock.value = new Date() }
onMounted(() => window.addEventListener('focus', updateClock))
onUnmounted(() => window.removeEventListener('focus', updateClock))
const maxDate = computed(() => lastClosedDay(timezone.value, clock.value))
const day = computed(() => {
  const selected = queryString(route.query, 'date')
  return isClosedDay(selected, timezone.value) ? selected : maxDate.value
})
const supported = Intl as typeof Intl & { supportedValuesOf?: (key: 'timeZone') => string[] }
const timezones = computed(() => [...new Set([
  timezone.value, browserTimezone(), 'Asia/Shanghai', 'UTC', 'Asia/Tokyo', 'Asia/Singapore',
  'Europe/London', 'Europe/Berlin', 'America/New_York', 'America/Los_Angeles',
  ...(supported.supportedValuesOf?.('timeZone') ?? []),
])])
function onZone(event: Event) {
  const zone = (event.target as HTMLSelectElement).value
  navigate({ timezone: zone, date: isClosedDay(day.value, zone) ? day.value : lastClosedDay(zone) })
}
function navigate(change: { view?: View; date?: string; group?: Dimension; timezone?: string }) {
  void router.replace({ query: { ...route.query, date: day.value, timezone: timezone.value, ...change } })
}
function onDate(e: Event) {
  const input = e.target as HTMLInputElement
  if (isClosedDay(input.value, timezone.value)) navigate({ date: input.value })
  else input.value = day.value
}
const dimension = computed<Dimension>(() => {
  const group = queryString(route.query, 'group')
  if (group === 'api_key') return group
  if (props.admin && view.value === 'installation' &&
      (group === 'department' || group === 'project' || group === 'member' || group === 'provider')) return group
  return 'model'
})
const filter = computed(() => JSON.stringify([view.value, day.value, timezone.value, dimension.value]))
const { data: report, loading, error, refresh } = useOverviewRequest<DailyReport | ChannelReport>(
  filter, signal => {
    const query = { date: day.value, timezone: timezone.value }
    return view.value === 'channels' ? dailyInsightsApi.channels(query, signal)
      : dailyInsightsApi.daily(view.value, query, dimension.value, signal)
  },
)
const timestamp = computed(() => report.value && new Date(report.value.generated_at).toLocaleString(undefined, {
  timeZone: report.value.timezone, month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit',
}))
</script>

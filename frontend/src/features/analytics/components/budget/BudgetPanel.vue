<template>
  <Card class="flex min-w-0 flex-col gap-4 p-5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h2 class="font-medium">
        {{ t('月度预算', 'Monthly budget') }}
      </h2>
      <Button
        size="sm"
        variant="outline"
        @click="openEditor"
      >
        <SlidersHorizontal class="mr-1.5 size-3.5" />
        {{ budget.limit ? t('调整预算', 'Edit budget') : t('设置预算', 'Set budget') }}
      </Button>
    </div>
    <div>
      <div class="flex flex-wrap items-baseline justify-between gap-1">
        <span class="break-all text-xl font-semibold tabular-nums">{{ usd(budget.spent) }}</span>
        <span class="text-sm text-muted-foreground">{{ budget.limit ? '/ ' + usd(budget.limit) : t('尚未设定', 'No limit set') }}</span>
      </div>
      <div
        v-if="share != null"
        class="mt-3 h-2 overflow-hidden rounded-full bg-muted"
      >
        <div
          class="h-full rounded-full"
          :class="share >= 1 ? 'bg-destructive' : share >= .8 ? 'bg-amber-500' : 'bg-teal-600 dark:bg-teal-400'"
          :style="{ width: Math.min(100, share * 100) + '%' }"
        />
      </div>
      <p class="mt-2 text-xs text-muted-foreground">
        {{ month }} · {{ budget.complete ? t('累计应计', 'Billed to date') : t('仅已知金额', 'Known subtotal only') }}
        <span v-if="share != null"> · {{ t('已用', 'Used') }} {{ pct(share) }}</span>
      </p>
    </div>
    <div class="space-y-3 border-t pt-4 text-sm tabular-nums">
      <p class="flex flex-wrap justify-between gap-1">
        <span class="text-muted-foreground">{{ t('剩余预算', 'Remaining') }}</span><strong>{{ usd(budget.remaining) }}</strong>
      </p>
      <p class="flex flex-wrap justify-between gap-1">
        <span class="text-muted-foreground">{{ t('预计月底', 'Month-end forecast') }}</span><strong>{{ usd(budget.forecast) }}</strong>
      </p>
      <p
        v-if="budget.daily_allowance"
        class="flex flex-wrap justify-between gap-1"
      >
        <span class="text-muted-foreground">{{ t('余下日均可用', 'Daily allowance') }}</span><strong>{{ usd(budget.daily_allowance) }}</strong>
      </p>
    </div>
    <div
      class="mt-auto rounded-lg p-3 text-xs leading-relaxed"
      :class="warning ? 'bg-amber-500/10 text-amber-800 dark:text-amber-300' : 'bg-muted/60 text-muted-foreground'"
    >
      <div
        v-if="warning"
        role="status"
        class="mb-1 flex items-center gap-1.5 font-semibold"
      >
        <TriangleAlert class="size-4 shrink-0" />{{ warning }}
      </div>
      {{ hint }}
    </div>
    <Dialog
      :open="editing"
      :title="t('月度预算', 'Monthly budget') + ' · ' + month"
      size="sm"
      :description="report.scope === 'personal' ? t('仅用于个人预警，不限制请求。', 'Personal alerts only. Requests remain available.') : t('全站共用的应计费用预算。仅用于预警，不限制请求。', 'Shared installation budget for billable usage. Alerts only.')"
      :persistent="saving"
      @update:open="v => !saving && (editing = v)"
    >
      <form
        id="insights-budget"
        class="space-y-3"
        @submit.prevent="save(false)"
      >
        <label class="grid gap-2 text-sm">
          {{ t('预算金额', 'Budget amount') }} (USD)
          <input
            v-model.trim="amount"
            required
            inputmode="decimal"
            maxlength="21"
            placeholder="1000.00"
            class="h-10 rounded-lg border bg-background px-3 tabular-nums"
            :disabled="saving"
          >
        </label>
        <p class="text-xs text-muted-foreground">
          {{ t('按折后、套餐抵扣前的费用统计，最多 8 位小数。', 'After discounts and before plan credits. Up to 8 decimal places.') }}
        </p>
        <p
          v-if="error"
          role="alert"
          class="text-sm text-destructive"
        >
          {{ error }}
        </p>
      </form>
      <template #footer>
        <div class="flex w-full flex-wrap items-center justify-end gap-2">
          <Button
            v-if="budget.limit"
            variant="ghost"
            class="mr-auto text-destructive"
            :disabled="saving"
            @click="save(true)"
          >
            {{ t('清除预算', 'Clear budget') }}
          </Button>
          <Button
            variant="outline"
            :disabled="saving"
            @click="editing = false"
          >
            {{ t('取消', 'Cancel') }}
          </Button>
          <Button
            type="submit"
            form="insights-budget"
            :disabled="saving"
          >
            {{ t('保存', 'Save') }}
          </Button>
        </div>
      </template>
    </Dialog>
  </Card>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import { SlidersHorizontal, TriangleAlert } from 'lucide-vue-next'
import { Button, Card, Dialog } from '@/components/ui'
import { dailyInsightsApi, type DailyReport } from '@/api/dailyInsights'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'
import { asNumber, divide, errorText, pct, usd, validateBudget } from '../../utils/format'

const props = defineProps<{ report: DailyReport }>()
const emit = defineEmits<{ refresh: [] }>()
const { t } = useOverviewI18n()
const budget = computed(() => props.report.budget)
const month = computed(() => props.report.date.slice(0, 7))
const share = computed(() => budget.value.complete
  ? divide(asNumber(budget.value.spent), Number(budget.value.limit)) : null)
const warning = computed(() => {
  const b = budget.value
  if (!b.complete) return t('本月数据不完整', 'Partial month data')
  if (Number(b.remaining) < 0) return t('已超预算 ', 'Over budget by ') + usd(-Number(b.remaining))
  if (Number(b.projected_excess) > 0) return t('预计超支 ', 'Projected overrun ') + usd(b.projected_excess)
  if ((share.value ?? 0) >= .8) return t('已使用预算的 ', 'Budget used ') + pct(share.value)
  return ''
})
const hint = computed(() => {
  const b = budget.value
  if (!b.complete || (b.sample_days < 7 && b.remaining_days)) return t('存在历史缺口、缺价或待结算请求，已暂停预测。', 'Forecast paused for missing history, prices or pending charges.')
  if (!b.remaining_days) return t('已到月末，显示本月实际应计合计。', 'Month closed. Showing actual billable charges.')
  if (b.forecast == null) return t('近七日没有可用于预测的请求。', 'No requests in the seven-day sample.')
  return t('按近 7 个完整日的日均费用推算，剩余 ', 'Based on the last 7 complete days. ') + b.remaining_days + t(' 天。', ' days remaining.')
})
const editing = ref(false)
const amount = ref('')
const saving = ref(false)
const error = ref('')
function openEditor() {
  amount.value = budget.value.limit?.replace(/(\.\d*?)0+$/, '$1').replace(/\.$/, '') ?? ''
  error.value = ''
  editing.value = true
}
async function save(clear: boolean) {
  if (saving.value) return
  if (!clear && !validateBudget(amount.value)) {
    error.value = t('请输入正数，整数最多 12 位，小数最多 8 位。', 'Enter a positive amount up to 12 whole and 8 fractional digits.')
    return
  }
  saving.value = true
  error.value = ''
  try {
    await dailyInsightsApi.setBudget(props.report.scope, month.value, clear ? null : amount.value)
    editing.value = false
    emit('refresh')
  } catch (e) {
    error.value = errorText(e, t('预算保存失败', 'Could not save budget'))
  } finally { saving.value = false }
}
</script>

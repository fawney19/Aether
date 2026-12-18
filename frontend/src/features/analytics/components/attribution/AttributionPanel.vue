<template>
  <Card class="min-w-0 p-5">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h2 class="font-medium">
          {{ t('费用变化归因', 'What changed') }}
        </h2>
        <p class="mt-1 text-xs text-muted-foreground">
          {{ t('对比上一日，按应计金额增量排序', 'Compared with the previous day, sorted by change') }}
        </p>
      </div>
      <select
        class="h-9 max-w-full rounded-lg border bg-background px-3 text-sm"
        :aria-label="t('归因维度', 'Group by')"
        :value="report.group_by"
        @change="emit('group', ($event.target as HTMLSelectElement).value as Dimension)"
      >
        <option
          v-for="option in dimensions"
          :key="option"
          :value="option"
        >
          {{ names[option] }}
        </option>
      </select>
    </div>
    <div
      v-if="report.scope === 'installation'"
      class="mt-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground"
    >
      <template v-if="report.group_by === 'api_key'">
        {{ t('显示当前归属。调整仅影响保存后发起的请求。', 'Labels show current assignments. Changes apply to future requests.') }}
      </template>
      <template v-else-if="report.group_by === 'department' || report.group_by === 'project'">
        {{ t('按请求发生时的归属统计。缺少历史映射的费用计入未分配。', 'Attribution uses request time. Unmapped costs remain unassigned.') }}
        <button
          type="button"
          class="font-medium text-primary underline-offset-2 hover:underline"
          @click="emit('group', 'api_key')"
        >
          {{ t('按 API Key 分配', 'Assign by API key') }}
        </button>
      </template>
    </div>
    <p
      v-if="!report.groups.length"
      class="py-8 text-center text-sm text-muted-foreground"
    >
      {{ t('这两天暂无用量', 'No usage on either day') }}
    </p>
    <template v-else>
      <div
        v-if="driver && driver.change"
        class="my-4 rounded-lg bg-muted/50 px-4 py-3 text-sm leading-relaxed"
      >
        <span class="break-all font-medium">{{ groupLabel(driver, t) }}</span>
        · {{ t('应计变化', 'Change') }} <strong class="tabular-nums">{{ usd(driver.change.delta, true) }}</strong>
        <span v-if="driver.change.volume != null">
          · {{ t('请求量影响', 'Volume') }} {{ usd(driver.change.volume, true) }}
          · {{ t('单次均价影响', 'Price per request') }} {{ usd(driver.change.per_request, true) }}
        </span>
        <span v-else> · {{ t('前日无请求', 'No previous requests') }}</span>
      </div>
      <p
        v-else-if="!report.change"
        class="my-3 text-sm text-amber-700 dark:text-amber-300"
      >
        {{ t('部分费用未确认，暂不计算变化。', 'Change is hidden until costs are complete.') }}
      </p>
      <ReportTable
        v-slot="{ row }"
        class="mt-3"
        :title="names[report.group_by]"
        :rows="listed"
        :columns="columns"
        :row-key="row => JSON.stringify([row.other, row.id])"
      >
        <RouterLink
          v-if="row.link"
          :to="row.link"
          class="inline-flex max-w-full items-center gap-1 break-all hover:underline"
        >
          {{ groupLabel(row, t) }} <ArrowUpRight class="size-3 shrink-0 text-muted-foreground" />
        </RouterLink>
        <span
          v-else
          class="break-all"
        >{{ groupLabel(row, t) }}</span>
        <button
          v-if="canAssign && row.id && !row.other"
          type="button"
          class="mt-1 block max-w-full break-all text-left text-xs text-primary hover:underline"
          @click="edit(row)"
        >
          {{ [row.department, row.project].filter(Boolean).join(' / ') || t('设置归属', 'Set assignment') }} <Pencil class="inline size-3" />
        </button>
      </ReportTable>
      <div class="mt-3 flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
        <span>{{ t('先按前日均价估算请求量影响，其余变化归入单次均价。新分组仅显示总变化。', 'Volume uses the previous unit cost. The residual is the price effect. New groups show total change only.') }}</span>
        <Button
          v-if="report.groups.length > 8"
          variant="ghost"
          size="sm"
          @click="expanded = !expanded"
        >
          {{ expanded ? t('收起', 'Collapse') : t('显示全部', 'Show all') + ' (' + report.groups.length + ')' }}
        </Button>
      </div>
      <p
        v-if="report.groups.some(g => g.other)"
        class="mt-2 text-xs text-muted-foreground"
      >
        {{ t('按变化绝对值保留前 100 组，其余合并统计。', 'The 100 largest absolute changes are shown individually. Others are combined.') }}
      </p>
    </template>
    <Dialog
      :open="selected != null"
      :title="t('设置 API Key 归属', 'Assign API key')"
      :description="selected ? groupLabel(selected, t) : ''"
      size="sm"
      :persistent="saving"
      @update:open="v => !v && !saving && (selected = null)"
    >
      <form
        id="key-attribution"
        class="grid gap-4"
        @submit.prevent="save"
      >
        <label class="grid gap-2 text-sm">{{ t('部门', 'Department') }}
          <input
            v-model.trim="department"
            maxlength="64"
            class="h-10 rounded-lg border bg-background px-3"
            :disabled="saving"
          >
        </label>
        <label class="grid gap-2 text-sm">{{ t('项目', 'Project') }}
          <input
            v-model.trim="project"
            maxlength="64"
            class="h-10 rounded-lg border bg-background px-3"
            :disabled="saving"
          >
        </label>
        <p class="text-xs text-muted-foreground">
          {{ t('保存后生效。留空取消分配，已发生的请求保留原归属。', 'Effective on save. Clear a field to unassign it. Past requests keep their original labels.') }}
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
        <Button
          variant="outline"
          :disabled="saving"
          @click="selected = null"
        >
          {{ t('取消', 'Cancel') }}
        </Button>
        <Button
          type="submit"
          form="key-attribution"
          :disabled="saving"
        >
          {{ t('保存', 'Save') }}
        </Button>
      </template>
    </Dialog>
  </Card>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import { ArrowUpRight, Pencil } from 'lucide-vue-next'
import { Card, Button, Dialog } from '@/components/ui'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'
import { dailyInsightsApi, type Dimension, type Contribution, type DailyReport } from '@/api/dailyInsights'
import ReportTable from '../ReportTable.vue'
import { type ReportColumn, count, dimensionNames, groupUsageLink, groupLabel, errorText, usd, unitPrice } from '../../utils/format'

const props = defineProps<{ report: DailyReport }>()
const emit = defineEmits<{ group: [value: Dimension]; refresh: [] }>()
const { t } = useOverviewI18n()
const names = computed(() => dimensionNames(t))
const dimensions = computed<Dimension[]>(() => props.report.scope === 'installation'
  ? ['model', 'project', 'department', 'member', 'api_key', 'provider'] : ['model', 'api_key'])
const expanded = ref(false)
const listed = computed(() => props.report.groups.slice(0, expanded.value ? undefined : 8)
  .map(row => ({ ...row, link: groupUsageLink(props.report, row) })))
type ListedGroup = Contribution & { link: ReturnType<typeof groupUsageLink> }
const columns = computed<ReportColumn<ListedGroup>[]>(() => [
  { label: t('请求', 'Requests'), display: row => count(row.current.requests) },
  { label: t('每千次', 'Per 1k'), display: row => usd(unitPrice(row.current)) },
  { label: t('前日应计', 'Previous'), display: row => usd(row.previous.billable), tone: () => 'text-muted-foreground' },
  { label: t('当日应计', 'Billable'), display: row => usd(row.current.billable), tone: () => 'font-medium' },
  {
    label: t('变化', 'Delta'), display: row => usd(row.change?.delta, true), primary: true,
    tone: row => Number(row.change?.delta) > 0 ? 'text-amber-700 dark:text-amber-300'
      : Number(row.change?.delta) < 0 ? 'text-teal-700 dark:text-teal-300' : '',
  },
  { label: t('请求量影响', 'Volume'), display: row => usd(row.change?.volume, true) },
  { label: t('均价影响', 'Price'), display: row => usd(row.change?.per_request, true) },
])
const driver = computed(() => {
  const direction = Math.sign(Number(props.report.change?.delta))
  if (!direction) return null
  const groups = direction < 0 ? props.report.groups.slice().reverse() : props.report.groups
  return groups.find(g => !g.other && g.change && direction === Math.sign(Number(g.change.delta)))
})
const canAssign = computed(() => props.report.scope === 'installation' && props.report.group_by === 'api_key')
const selected = ref<Contribution | null>(null)
const project = ref('')
const department = ref('')
const error = ref('')
const saving = ref(false)
function edit(row: Contribution) {
  selected.value = row
  project.value = row.project ?? ''
  department.value = row.department ?? ''
  error.value = ''
}
async function save() {
  if (!selected.value?.id || !canAssign.value || saving.value) return
  saving.value = true
  error.value = ''
  try {
    await dailyInsightsApi.assign({ api_key_id: selected.value.id, project: project.value || null, department: department.value || null })
    selected.value = null
    emit('refresh')
  } catch (e) {
    error.value = errorText(e, t('归属保存失败', 'Could not save assignment'))
  } finally { saving.value = false }
}
</script>

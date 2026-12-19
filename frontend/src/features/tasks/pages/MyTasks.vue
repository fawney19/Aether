<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ChevronLeft, ChevronRight, Copy, Film, RefreshCw, Search, X } from 'lucide-vue-next'
import { listMyTasks, taskStatuses, type PersonalTaskPage, type TaskStatus } from '@/api/myTasks'
import { useClipboard } from '@/composables/useClipboard'
import { useI18n } from '@/i18n'
import { useAuthStore } from '@/stores/auth'
import TaskDetails from '../components/TaskDetails.vue'
import { formatDateTimeCompact } from '@/utils/format'

const auth = useAuthStore()
const { t, locale } = useI18n()
const tr = (zh: string, en: string) => locale.value === 'zh-CN' ? zh : en
const { copyToClipboard } = useClipboard()
const labels = computed<Record<TaskStatus, string>>(() => ({
  pending: tr('待处理', 'Pending'),
  submitted: tr('已提交', 'Submitted'),
  queued: tr('排队中', 'Queued'),
  processing: tr('生成中', 'Processing'),
  completed: tr('已完成', 'Completed'),
  failed: tr('失败', 'Failed'),
  cancelled: tr('已取消', 'Cancelled'),
  expired: tr('已过期', 'Expired'),
  deleted: tr('已删除', 'Deleted'),
}))

const expanded = ref<string>()
const status = ref<TaskStatus | ''>('')
const model = ref('')
const page = ref(1)
const data = ref<PersonalTaskPage>()
const hasMore = computed(() => data.value?.pagination?.has_more ?? data.value?.has_more ?? false)
const loading = ref(false)
const failed = ref(false)
const filtered = computed(() => !!(status.value || model.value.trim()))
const active = computed(() => data.value?.items.some(item =>
  ['pending', 'submitted', 'queued', 'processing'].includes(item.status)))
let current: AbortController | undefined
let timer: ReturnType<typeof setTimeout> | undefined

function stop() {
  clearTimeout(timer)
  current?.abort()
  current = undefined
}

async function load() {
  stop()
  if (!auth.user) return
  const request = new AbortController()
  current = request
  failed.value = false
  loading.value = true
  try {
    const result = await listMyTasks({
      page: page.value, page_size: 20,
      model: model.value.trim() || undefined, status: status.value || undefined,
    }, request.signal)
    if (current !== request) return
    data.value = result
    if (active.value && !document.hidden) timer = setTimeout(load, 15000)
  } catch {
    if (current === request) failed.value = true
  } finally {
    if (current === request) loading.value = false
  }
}

function onVisibilityChange() {
  if (document.hidden) clearTimeout(timer)
  else if (active.value && !loading.value) void load()
}

function goTo(next: number, delay = 0) {
  stop()
  expanded.value = undefined
  page.value = next
  data.value = undefined
  failed.value = false
  loading.value = true
  if (delay) timer = setTimeout(load, delay)
  else void load()
}

watch(() => auth.user?.id, () => {
  model.value = ''
  status.value = ''
  goTo(1)
}, { immediate: true })
onMounted(() => document.addEventListener('visibilitychange', onVisibilityChange))
onBeforeUnmount(() => {
  stop()
  document.removeEventListener('visibilitychange', onVisibilityChange)
})
</script>

<template>
  <section class="my-tasks">
    <header>
      <div>
        <h1>{{ t('nav.asyncTasks') }}</h1>
        <p>{{ tr('查看当前账号提交的视频生成任务。', 'Track video jobs submitted by your account.') }}</p>
      </div>
      <button
        type="button"
        :disabled="loading"
        @click="load"
      >
        <RefreshCw :class="{ 'animate-spin': loading }" />
        {{ tr('刷新', 'Refresh') }}
      </button>
    </header>
    <div class="task-panel">
      <form
        class="task-filter"
        @submit.prevent="goTo(1)"
      >
        <label>
          <Search />
          <input
            v-model="model"
            maxlength="128"
            :placeholder="tr('搜索模型', 'Search models')"
            :aria-label="tr('搜索模型', 'Search models')"
            @input="goTo(1, 300)"
          >
        </label>
        <select
          v-model="status"
          :aria-label="tr('任务状态', 'Task status')"
          @change="goTo(1)"
        >
          <option value="">
            {{ tr('全部状态', 'All statuses') }}
          </option>
          <option
            v-for="key in taskStatuses"
            :key="key"
            :value="key"
          >
            {{ labels[key] }}
          </option>
        </select>
        <button
          v-if="filtered"
          type="button"
          :aria-label="tr('清空筛选', 'Clear filters')"
          @click="model = ''; status = ''; goTo(1)"
        >
          <X />
        </button>
      </form>

      <div
        v-if="failed"
        class="empty"
        role="alert"
      >
        <p>{{ tr('暂时无法读取任务，请稍后重试。', 'Could not load your tasks. Try again shortly.') }}</p>
        <button
          type="button"
          @click="load"
        >
          {{ tr('重试', 'Try again') }}
        </button>
      </div>
      <div
        v-else-if="!data?.items.length"
        class="empty"
        role="status"
      >
        <RefreshCw
          v-if="loading"
          class="animate-spin"
        />
        <Film v-else />
        <strong v-if="loading">{{ tr('正在加载任务…', 'Loading tasks…') }}</strong>
        <strong v-else-if="filtered || page > 1">{{ tr('没有符合条件的任务', 'No matching tasks') }}</strong>
        <template v-else>
          <strong>{{ tr('还没有视频任务', 'No video jobs yet') }}</strong>
          <p>{{ tr('通过 API 提交视频生成请求后，可以在这里查看进度和结果状态。', 'Submit a video request through the API to see its progress here.') }}</p>
          <RouterLink to="/dashboard/models">
            {{ t('nav.modelCatalog') }} <ChevronRight />
          </RouterLink>
        </template>
      </div>
      <ul
        v-else
        :aria-busy="loading"
      >
        <li
          v-for="item in data.items"
          :key="item.id"
        >
          <div class="task-id">
            <strong>{{ item.model || '—' }}</strong>
            <button
              type="button"
              :title="tr('复制任务 ID', 'Copy task ID')"
              @click="copyToClipboard(item.id)"
            >
              <span>{{ item.id }}</span><Copy />
            </button>
          </div>
          <div class="spec">
            {{ [item.resolution, item.aspect_ratio, item.duration_seconds && item.duration_seconds + 's'].filter(Boolean).join(' · ') || '—' }}
          </div>
          <div class="progress">
            <span :data-status="item.status">{{ labels[item.status] }}</span>
            <span v-if="item.status === 'processing'">{{ item.progress_percent }}%</span>
          </div>
          <div class="created">
            {{ tr('提交于', 'Submitted') }} {{ item.created_at ? formatDateTimeCompact(item.created_at) : '—' }}
            <p v-if="item.completed_at">
              {{ tr('完成于', 'Completed') }} {{ formatDateTimeCompact(item.completed_at) }}
            </p>
          </div>
          <button
            type="button"
            class="expand"
            :aria-expanded="expanded === item.id"
            @click="expanded = expanded === item.id ? undefined : item.id"
          >
            {{ expanded === item.id ? tr('收起', 'Close') : tr('详情', 'Details') }}
          </button>
          <TaskDetails
            v-if="expanded === item.id"
            class="detail"
            :task-id="item.id"
            :status="item.status"
          />
        </li>
      </ul>
      <footer v-if="page > 1 || hasMore">
        <button
          type="button"
          :disabled="page === 1 || loading"
          @click="goTo(page - 1)"
        >
          <ChevronLeft /> {{ tr('上一页', 'Previous') }}
        </button>
        {{ tr('第 ' + page + ' 页', 'Page ' + page) }}
        <button
          type="button"
          :disabled="!hasMore || loading"
          @click="goTo(page + 1)"
        >
          {{ tr('下一页', 'Next') }} <ChevronRight />
        </button>
      </footer>
    </div>
  </section>
</template>

<style scoped>
.my-tasks { font-size: 14px; color: var(--foreground); }
header, .task-filter, footer, label, button, a, .progress { display: flex; align-items: center; gap: 8px; }
header { justify-content: space-between; margin-bottom: 20px; }
h1 { font-family: var(--font-title, inherit); font-size: 24px; font-weight: 600; letter-spacing: -.025em; }
p, .spec, .created, footer, label { color: var(--muted-foreground); font-size: 13px; }
header p { margin-top: 5px; }
svg { width: 16px; height: 16px; flex: none; }
button, select, label { padding: 0 12px; border: 1px solid var(--border); background: var(--card); height: 36px; border-radius: var(--r-control, 9px); font-size: 13px; white-space: nowrap; }
button, select { cursor: pointer; }
button:disabled { opacity: .5; cursor: default; }
button:not(:disabled):hover, select:hover { background: var(--accent); }
label { min-width: 0; width: min(100%, 320px); }
label:focus-within { border-color: var(--ring); }
input { width: 100%; min-width: 0; outline: none; background: transparent; color: var(--foreground); }
.task-panel { overflow: hidden; border: 1px solid var(--border); background: var(--card); border-radius: var(--r-panel, 16px); }
.task-filter { padding: 16px 20px; border-bottom: 1px solid var(--border); }
.empty { display: flex; text-align: center; flex-direction: column; align-items: center; gap: 10px; padding: 80px 22px; }
.empty > svg { width: 34px; height: 34px; color: var(--muted-foreground); stroke-width: 1.5; margin-bottom: 6px; }
.empty a { margin-top: 7px; color: var(--primary); }
li { display: grid; grid-template-columns: minmax(0, 1.6fr) 1fr 1fr 1.3fr auto; align-items: center; gap: 12px; padding: 16px 20px; }
li + li, footer { border-top: 1px solid var(--border); }
.task-id { min-width: 0; overflow-wrap: anywhere; }
.task-id button { max-width: 100%; padding: 0; border: 0; height: 24px; color: var(--muted-foreground); font: 12px var(--mono, monospace); }
.task-id span { overflow: hidden; text-overflow: ellipsis; }
.task-id svg { width: 13px; }
.progress { font-size: 13px; font-variant-numeric: tabular-nums; }
.progress span:first-child { padding: 3px 9px; border-radius: 8px; background: var(--muted); }
[data-status="completed"] { color: var(--ok, var(--primary)); }
[data-status="processing"] { color: var(--primary); }
[data-status="failed"] { color: var(--destructive); }
.created { text-align: end; }
.detail { grid-column: 1 / -1; }
.expand { justify-self: end; }
footer { justify-content: flex-end; gap: 15px; padding: 12px 20px; }
@media (max-width: 760px) {
  li { grid-template-columns: minmax(0, 1fr) auto; }
  .expand { grid-column: 1 / -1; height: 30px; }
  .progress { grid-column: 2; grid-row: 1; justify-content: end; }
  .created, .created p, .spec { font-size: 11px; }
  .task-filter, li, footer { padding: 12px; }
  .task-filter { flex-wrap: wrap; }
  label { flex: 1; min-width: 110px; }
  footer { justify-content: space-between; }
}
</style>

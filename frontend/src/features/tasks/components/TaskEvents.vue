<script setup lang="ts">
import { computed, ref, shallowRef } from 'vue'
import { ChevronDown, RefreshCw } from 'lucide-vue-next'
import { asyncTasksApi, type AsyncTaskEventPage } from '@/api/asyncTasks'
import { useLatestRequest } from '@/composables/useLatestRequest'
import { useI18n } from '@/i18n'
import { formatDateTimeFull } from '@/utils/format'

const props = defineProps<{ taskId: string }>()
const { t, locale } = useI18n()
const tr = (zh: string, en: string) => locale.value === 'zh-CN' ? zh : en
const { run, loading, cancel } = useLatestRequest()
const expanded = ref(false)
const data = shallowRef<AsyncTaskEventPage>()
const failedPage = ref<number>()
const hasMore = computed(() => {
  const result = data.value
  return result?.pagination?.has_more ?? (!!result && result.items.length === result.page_size)
})

function eventLabel(type: string) {
  switch (type) {
    case 'queued': return tr('已入队', 'Queued')
    case 'running': return tr('执行中', 'Running')
    case 'succeeded': return tr('执行成功', 'Succeeded')
    case 'failed': return tr('执行失败', 'Failed')
    case 'skipped': return tr('已跳过', 'Skipped')
    case 'cancel_requested': return tr('已请求取消', 'Cancellation requested')
    case 'worker_boot': return tr('工作进程已启动', 'Worker started')
    default: return type
  }
}

function load(page: number) {
  failedPage.value = undefined
  return run(
    signal => asyncTasksApi.getEvents(props.taskId, page, signal),
    result => { data.value = result },
    () => { failedPage.value = page },
  )
}

function toggle() {
  expanded.value = !expanded.value
  if (expanded.value) {
    void load(1)
  } else {
    cancel()
    data.value = undefined
  }
}
</script>

<template>
  <section class="rounded-lg border border-border/60">
    <button
      type="button"
      class="flex w-full items-center justify-between gap-2 rounded-lg px-3 py-2.5 text-sm font-medium hover:bg-muted/40"
      :aria-expanded="expanded"
      @click="toggle"
    >
      {{ tr('任务事件', 'Task events') }}
      <ChevronDown
        aria-hidden="true"
        class="size-4 text-muted-foreground transition-transform"
        :class="{ 'rotate-180': expanded }"
      />
    </button>
    <div
      v-if="expanded"
      class="space-y-2 border-t border-border/60 px-3 py-2 text-xs"
      :aria-busy="loading"
    >
      <div
        v-if="failedPage"
        role="alert"
        class="flex items-center justify-between gap-2 text-destructive"
      >
        {{ t('ui.failedToLoadEvents') }}
        <button
          type="button"
          class="rounded px-2 py-1 hover:bg-muted"
          @click="load(failedPage)"
        >
          {{ tr('重试', 'Retry') }}
        </button>
      </div>
      <p
        v-if="loading"
        role="status"
        class="py-2 text-muted-foreground"
      >
        {{ tr('正在加载事件…', 'Loading events…') }}
      </p>
      <template v-if="data">
        <ol
          v-if="data.items.length"
          :key="data.page"
          class="max-h-72 divide-y divide-border/50 overflow-y-auto"
        >
          <li
            v-for="event in data.items"
            :key="event.id"
            class="space-y-1 py-2"
          >
            <div class="flex flex-wrap items-center justify-between gap-1">
              <span class="break-all font-medium">{{ eventLabel(event.event_type) }}</span>
              <time
                class="text-muted-foreground"
                :datetime="event.created_at"
              >{{ formatDateTimeFull(event.created_at) }}</time>
            </div>
            <p
              v-if="event.message && event.message !== event.event_type"
              class="whitespace-pre-wrap break-words text-foreground/80"
            >
              {{ event.message }}
            </p>
          </li>
        </ol>
        <p
          v-else-if="!loading"
          class="py-2 text-muted-foreground"
        >
          {{ tr('暂无任务事件', 'No task events yet') }}
        </p>
        <div class="flex flex-wrap items-center justify-end gap-2 border-t border-border/50 pt-2">
          <button
            type="button"
            class="mr-auto flex items-center gap-1 rounded py-1 text-muted-foreground hover:text-foreground disabled:opacity-50"
            :disabled="loading"
            @click="load(data.page)"
          >
            <RefreshCw class="size-3" /> {{ tr('刷新', 'Refresh') }}
          </button>
          <template v-if="data.page > 1 || hasMore">
            <button
              type="button"
              class="rounded px-2 py-1 hover:bg-muted disabled:opacity-50"
              :disabled="loading || data.page <= 1"
              @click="load(data.page - 1)"
            >
              {{ tr('上一页', 'Previous') }}
            </button>
            <span aria-live="polite">{{ tr('第 ' + data.page + ' 页', 'Page ' + data.page) }}</span>
            <button
              type="button"
              class="rounded px-2 py-1 hover:bg-muted disabled:opacity-50"
              :disabled="loading || !hasMore"
              @click="load(data.page + 1)"
            >
              {{ tr('下一页', 'Next') }}
            </button>
          </template>
        </div>
      </template>
    </div>
  </section>
</template>

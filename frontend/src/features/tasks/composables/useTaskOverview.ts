import { computed, onMounted, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { useDocumentVisibility } from '@vueuse/core'
import {
  asyncTasksApi,
  type AsyncTaskItem,
  type AsyncTaskStatsResponse,
  type AsyncTaskStatus,
} from '@/api/asyncTasks'
import { useLatestRequest } from '@/composables/useLatestRequest'
import { useToast } from '@/composables/useToast'
import { useI18n } from '@/i18n'
import { log } from '@/utils/logger'

const runningStatuses = new Set(['running', 'retrying', 'processing', 'submitted', 'pending', 'queued'])

export function isRunningStatus(status: string): boolean {
  return runningStatuses.has(status)
}

export function useTaskOverview() {
  const { t } = useI18n()
  const { toast } = useToast()
  const visibility = useDocumentVisibility()
  const listRequest = useLatestRequest()
  const statsRequest = useLatestRequest()
  const tasks = ref<AsyncTaskItem[]>([])
  const stats = shallowRef<AsyncTaskStatsResponse | null>(null)
  const total = ref(0)
  const currentPage = ref(1)
  const pageSize = ref(20)
  const filterStatus = ref('all')
  const filterModel = ref('')
  const listFailed = ref(false)
  const statsFailed = ref(false)
  const typing = ref(false)
  const loading = computed(() => typing.value || listRequest.loading.value)
  let filterTimeout: ReturnType<typeof setTimeout> | undefined
  let lastScope = ''

  function updateStats(value: AsyncTaskStatsResponse) {
    stats.value = value
    statsFailed.value = false
  }

  function fetchStats() {
    return statsRequest.run(
      signal => asyncTasksApi.getStats(signal),
      updateStats,
      error => {
        statsFailed.value = true
        log.error('Failed to fetch task statistics', error)
      },
    )
  }

  function clearPage() {
    tasks.value = []
    total.value = 0
    listFailed.value = false
    lastScope = ''
  }

  async function readPage(refreshStats: boolean) {
    clearTimeout(filterTimeout)
    typing.value = false
    const scope = JSON.stringify([filterStatus.value, filterModel.value.trim(), currentPage.value, pageSize.value])
    if (scope !== lastScope) clearPage()
    listFailed.value = false
    const includeStats = refreshStats || !stats.value || statsFailed.value
    if (includeStats) statsRequest.cancel()
    let fallback: Promise<void> | undefined
    await listRequest.run(
      signal => asyncTasksApi.list({
        status: filterStatus.value !== 'all' ? filterStatus.value as AsyncTaskStatus : undefined,
        task_key: filterModel.value.trim() || undefined,
        page: currentPage.value,
        page_size: pageSize.value,
        include_stats: includeStats,
        include_definitions: false,
        signal,
      }),
      response => {
        lastScope = scope
        tasks.value = response.items
        total.value = response.pagination?.total ?? response.total
        if (response.stats) updateStats(response.stats)
        else if (includeStats) fallback = fetchStats()
      },
      error => {
        // Statistics remain useful when the list fails or the server predates combined reads.
        if (includeStats) fallback = fetchStats()
        listFailed.value = true
        toast({
          get title() { return t('ui.failedToLoadTaskList') },
          description: error instanceof Error ? error.message : String(error),
          variant: 'destructive',
        })
      },
    )
    await fallback
  }

  function refreshOverview() {
    return readPage(true)
  }

  function goToPage(page: number) {
    currentPage.value = page
    return readPage(false)
  }

  function handlePageSizeChange(size: number) {
    pageSize.value = size
    return goToPage(1)
  }

  function applyFilter(status: string, query: string) {
    filterStatus.value = status
    filterModel.value = query
  }

  watch([filterStatus, filterModel], ([status, key], [previousStatus]) => {
    clearTimeout(filterTimeout)
    currentPage.value = 1
    if (status !== previousStatus || !key.trim()) {
      void readPage(false)
      return
    }
    listRequest.cancel()
    clearPage()
    typing.value = true
    filterTimeout = setTimeout(() => { void readPage(false) }, 400)
  })

  const poll = computed(() => visibility.value === 'visible' && tasks.value.some(task => isRunningStatus(task.status)))
  watch(poll, (active, _, onCleanup) => {
    if (!active) return
    const interval = setInterval(() => {
      if (!loading.value && !statsRequest.loading.value) void refreshOverview()
    }, 5000)
    onCleanup(() => clearInterval(interval))
  })
  onMounted(refreshOverview)
  onScopeDispose(() => clearTimeout(filterTimeout))

  return {
    loading, tasks, stats, total, currentPage, pageSize, filterStatus, filterModel,
    listFailed, statsFailed, goToPage, handlePageSizeChange, applyFilter, refreshOverview,
  }
}

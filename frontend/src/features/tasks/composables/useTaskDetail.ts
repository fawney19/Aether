import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { useDocumentVisibility } from '@vueuse/core'
import { asyncTasksApi, type AsyncTaskDetail, type AsyncTaskItem } from '@/api/asyncTasks'
import { useLatestRequest } from '@/composables/useLatestRequest'
import { useToast } from '@/composables/useToast'
import { useI18n } from '@/i18n'
import { log } from '@/utils/logger'

function requiresProxy(url: string): boolean {
  try {
    return new URL(url).hostname === 'generativelanguage.googleapis.com'
  } catch {
    return false
  }
}

function useVideoPreview() {
  const video = useLatestRequest()
  const preview = ref('')
  let source = ''
  let taskId = ''

  function clear() {
    video.cancel()
    if (preview.value) URL.revokeObjectURL(preview.value)
    preview.value = ''
    source = ''
    taskId = ''
  }

  function update(task: AsyncTaskDetail) {
    const urls = [task.video_url, ...(task.video_urls || [])]
      .filter((url): url is string => !!url && requiresProxy(url))
    const key = urls.length ? JSON.stringify([task.id, urls]) : ''
    if (source === key) return
    clear()
    if (!key) return
    source = key
    taskId = task.id
    void video.run(
      signal => asyncTasksApi.getVideoBlob(task.id, signal),
      blob => { preview.value = URL.createObjectURL(blob) },
      error => {
        source = ''
        log.error('Failed to load authenticated video preview', error)
      },
    )
  }

  function getVideoUrl(id: string, url: string) {
    if (!requiresProxy(url)) return url
    return id === taskId ? preview.value : ''
  }

  onScopeDispose(clear)
  return { clear, update, getVideoUrl }
}

export function useTaskDetail(canReadDetails: () => boolean) {
  const { toast } = useToast()
  const { t } = useI18n()
  const visibility = useDocumentVisibility()
  const detail = useLatestRequest()
  const usage = useLatestRequest()
  const video = useVideoPreview()
  const selectedTask = shallowRef<AsyncTaskDetail | null>(null)
  const showDetail = computed(() => !!selectedTask.value)
  const detailAutoRefresh = ref(false)
  const usageDetailOpen = ref(false)
  const usageRequestId = ref<string | null>(null)

  function closeDetail() {
    detailAutoRefresh.value = false
    detail.cancel()
    video.clear()
    selectedTask.value = null
  }

  watch(canReadDetails, allowed => {
    if (allowed) return
    closeDetail()
    usage.cancel()
    usageRequestId.value = null
    usageDetailOpen.value = false
  }, { flush: 'sync' })

  function readDetail(id: string, refresh = false) {
    if (!canReadDetails()) return Promise.resolve()
    return detail.run(
      signal => asyncTasksApi.getDetail(id, signal),
      value => {
        selectedTask.value = value
        video.update(value)
      },
      error => toast({
        get title() { return refresh ? t('ui.refreshFailed') : t('ui.failedToLoadTaskDetails') },
        description: error instanceof Error ? error.message : String(error),
        variant: 'destructive',
      }),
    )
  }

  function openTaskDetail(task: AsyncTaskItem) {
    if (selectedTask.value?.id !== task.id) closeDetail()
    return readDetail(task.id)
  }

  function toggleDetailAutoRefresh() {
    detailAutoRefresh.value = !detailAutoRefresh.value
  }

  watch([visibility, detailAutoRefresh], ([visible, enabled], _, onCleanup) => {
    if (!enabled || visible !== 'visible') return
    const refresh = () => {
      if (selectedTask.value && !detail.loading.value) void readDetail(selectedTask.value.id, true)
    }
    refresh()
    const interval = setInterval(refresh, 5000)
    onCleanup(() => clearInterval(interval))
  })

  function openUsageRecord(task: AsyncTaskItem) {
    if (!canReadDetails()) return Promise.resolve()
    return usage.run(
      signal => asyncTasksApi.getDetail(task.id, signal),
      value => {
        const requestId = value.request_metadata?.request_id
        if (requestId) {
          usageRequestId.value = requestId
          usageDetailOpen.value = true
        } else {
          toast({
            get title() { return t('ui.unableToOpenUsageRecord') },
            get description() { return t('ui.thisTaskHasNoLinkedRequestId') },
            variant: 'destructive',
          })
        }
      },
      error => toast({
        get title() { return t('ui.failedToLoadTaskInformation') },
        description: error instanceof Error ? error.message : String(error),
        variant: 'destructive',
      }),
    )
  }

  return {
    selectedTask, showDetail, detailAutoRefresh, openTaskDetail, closeDetail,
    toggleDetailAutoRefresh, getVideoUrl: video.getVideoUrl,
    usageDetailOpen, usageRequestId, openUsageRecord,
  }
}

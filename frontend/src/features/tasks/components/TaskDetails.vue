<script setup lang="ts">
import { ref, watch } from 'vue'
import { Copy, Play } from 'lucide-vue-next'
import { readMyTask, readMyVideo, type PersonalTaskDetail, type TaskStatus } from '@/api/myTasks'
import { useClipboard } from '@/composables/useClipboard'
import { useI18n } from '@/i18n'

const props = defineProps<{ taskId: string, status: TaskStatus }>()
const { locale } = useI18n()
const tr = (zh: string, en: string) => locale.value === 'zh-CN' ? zh : en
const { copyToClipboard } = useClipboard()
const detail = ref<PersonalTaskDetail>()
const failed = ref(false)
const loadingVideo = ref(false)
const videoFailed = ref(false)
const video = ref('')
const revision = ref(0)
let controller: AbortController

watch([() => props.taskId, () => props.status, revision], async (_, __, onCleanup) => {
  const request = new AbortController()
  controller = request
  onCleanup(() => {
    request.abort()
    if (video.value) URL.revokeObjectURL(video.value)
    video.value = ''
  })
  detail.value = undefined
  failed.value = videoFailed.value = loadingVideo.value = false
  try {
    const item = await readMyTask(props.taskId, request.signal)
    if (!request.signal.aborted) detail.value = item
  } catch {
    if (!request.signal.aborted) failed.value = true
  }
}, { immediate: true })

async function preview() {
  if (loadingVideo.value || video.value) return
  const { signal } = controller
  loadingVideo.value = true
  videoFailed.value = false
  try {
    const file = await readMyVideo(props.taskId, signal)
    if (!signal.aborted) video.value = URL.createObjectURL(file)
  } catch {
    if (!signal.aborted) videoFailed.value = true
  } finally {
    if (!signal.aborted) loadingVideo.value = false
  }
}
</script>

<template>
  <div class="task-detail">
    <button
      v-if="failed"
      type="button"
      @click="revision++"
    >
      {{ tr('无法读取任务，点击重试', 'Could not load details. Try again') }}
    </button>
    <p
      v-else-if="!detail"
      role="status"
    >
      {{ tr('正在读取详情…', 'Loading details…') }}
    </p>
    <template v-else>
      <button
        type="button"
        :title="tr('复制请求 ID', 'Copy request ID')"
        @click="copyToClipboard(detail.request_id)"
      >
        {{ tr('请求 ID', 'Request ID') }} · {{ detail.request_id }} <Copy :size="14" />
      </button>
      <template v-if="detail.prompt">
        <h3>{{ tr('提示词', 'Prompt') }}</h3>
        <p>{{ detail.prompt }}</p>
      </template>
      <template v-if="detail.has_video">
        <video
          v-if="video"
          :src="video"
          controls
          playsinline
          preload="metadata"
          @error="videoFailed = true"
        />
        <button
          v-else
          type="button"
          :disabled="loadingVideo"
          @click="preview"
        >
          <Play :size="15" />
          {{ loadingVideo ? tr('正在获取视频…', 'Loading video…') : tr('预览视频', 'Preview video') }}
        </button>
        <p
          v-if="videoFailed"
          role="alert"
        >
          {{ tr('视频暂时无法播放。', 'Video is unavailable.') }}
        </p>
      </template>
    </template>
  </div>
</template>

<style scoped>
.task-detail { display: grid; gap: 10px; padding: 16px; border-radius: var(--r-control, 9px); background: var(--muted); font-size: 13px; overflow-wrap: anywhere; }
button { justify-self: start; display: inline-flex; align-items: center; gap: 7px; color: var(--primary); cursor: pointer; }
button:hover { text-decoration: underline; }
h3 { font-weight: 600; }
p { white-space: pre-wrap; max-height: 240px; overflow: auto; line-height: 1.8; }
video { max-height: 60vh; width: min(100%, 720px); border-radius: var(--r-control, 9px); }
</style>

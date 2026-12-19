<template>
  <Teleport to="body">
    <Transition name="fade">
      <div
        v-if="isOpen"
        class="fixed inset-0 z-[60] flex items-center justify-center"
        @click.self="handleClose"
      >
        <div
          class="absolute inset-0 bg-black/30 backdrop-blur-sm"
          @click="handleClose"
        />
        <Card class="relative w-full max-w-6xl max-h-[85vh] min-h-[60vh] mx-4 shadow-2xl flex flex-col">
          <!-- 头部：标题 + 提供商/Key 选择 + 预览 -->
          <div class="px-4 py-2.5 border-b flex items-center gap-3 shrink-0 flex-wrap">
            <h3 class="text-sm font-semibold shrink-0">
              {{ t('ui.requestReplay') }}
            </h3>
            <Separator
              orientation="vertical"
              class="h-4"
            />

            <!-- 提供商选择 -->
            <div class="flex items-center gap-1.5 min-w-0">
              <label class="text-xs text-muted-foreground shrink-0">{{ t('nav.providers') }}</label>
              <select
                v-model="selectedProviderId"
                class="h-7 rounded-md border border-input bg-background px-2 text-xs min-w-[140px]"
                :disabled="replaying"
                @change="onProviderChange"
              >
                <option value="">
                  {{ t('ui.original') }}{{ detail?.provider || '-' }})
                </option>
                <option
                  v-for="p in providers"
                  :key="p.id"
                  :value="p.id"
                >
                  {{ p.name }}
                </option>
              </select>
            </div>

            <!-- Key 选择 -->
            <div class="flex items-center gap-1.5 min-w-0">
              <label class="text-xs text-muted-foreground shrink-0">Key</label>
              <select
                v-model="selectedKeyId"
                class="h-7 rounded-md border border-input bg-background px-2 text-xs min-w-[140px]"
                :disabled="replaying || loadingKeys"
                @change="clearResult"
              >
                <option value="">
                  {{ loadingKeys ? t('common.loading') : selectedProviderId ? t('ui.automaticSelection') : t('ui.originalKey') }}
                </option>
                <option
                  v-for="k in keys"
                  :key="k.id"
                  :value="k.id"
                >
                  {{ k.name }} ({{ k.api_key_masked }})
                </option>
              </select>
            </div>

            <!-- 右侧：预览 + 关闭 -->
            <div class="flex items-center gap-1 ml-auto shrink-0">
              <Button
                size="sm"
                :disabled="replaying || loadingKeys || !requestId"
                class="gap-1.5 h-7 text-xs"
                @click="doReplay"
              >
                <Loader2
                  v-if="replaying"
                  class="w-3.5 h-3.5 animate-spin"
                />
                <Play
                  v-else
                  class="w-3.5 h-3.5"
                />
                {{ replaying ? t('ui.replayPreparing') : t('ui.replayPreview') }}
              </Button>
              <Button
                variant="ghost"
                size="icon"
                class="h-7 w-7"
                @click="handleClose"
              >
                <X class="w-4 h-4" />
              </Button>
            </div>
          </div>

          <!-- 双栏内容区 -->
          <div class="flex-1 min-h-0 flex">
            <!-- ===== 左栏：请求 ===== -->
            <div class="w-1/2 flex flex-col min-h-0 border-r">
              <!-- 左栏头 -->
              <div class="px-4 py-1.5 border-b bg-muted/30 flex items-center justify-between shrink-0">
                <div class="flex items-center gap-2 min-w-0">
                  <span class="text-xs font-medium text-muted-foreground">{{ t('ui.request') }}</span>
                  <span
                    v-if="detail?.model"
                    class="text-[11px] text-muted-foreground/60 font-mono truncate"
                  >{{ detail.model }}</span>
                </div>
                <button
                  class="p-1 rounded transition-colors text-muted-foreground hover:bg-muted shrink-0"
                  :title="requestCopied ? t('common.copied') : t('ui.copyRequestBody')"
                  @click="copyRequestBody"
                >
                  <Check
                    v-if="requestCopied"
                    class="w-3 h-3 text-green-500"
                  />
                  <Copy
                    v-else
                    class="w-3 h-3"
                  />
                </button>
              </div>
              <!-- 左栏内容 -->
              <div class="flex-1 overflow-y-auto scrollbar-stable">
                <!-- 请求头（可折叠） -->
                <div class="border-b">
                  <button
                    class="w-full px-4 py-1.5 flex items-center gap-1.5 text-xs text-muted-foreground hover:bg-muted/30 transition-colors"
                    @click="showRequestHeaders = !showRequestHeaders"
                  >
                    <ChevronRight
                      class="w-3 h-3 transition-transform shrink-0"
                      :class="{ 'rotate-90': showRequestHeaders }"
                    />
                    <span class="font-medium">Headers</span>
                    <span class="text-muted-foreground/60 ml-0.5">({{ requestHeaderCount }})</span>
                  </button>
                  <div
                    v-if="showRequestHeaders && hasRequestHeaders"
                    class="px-4 pb-2.5"
                  >
                    <div class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-[11px] font-mono">
                      <template
                        v-for="(value, key) in displayRequestHeaders"
                        :key="key"
                      >
                        <span class="text-muted-foreground/70 text-right select-none">{{ key }}</span>
                        <span class="break-all">{{ value }}</span>
                      </template>
                    </div>
                  </div>
                </div>
                <!-- 请求体 -->
                <div class="border-b">
                  <div class="px-4 py-1.5 flex items-center gap-1.5 text-xs text-muted-foreground">
                    <span class="w-3 h-3 shrink-0" />
                    <span class="font-medium">Body</span>
                  </div>
                </div>
                <div class="px-4 py-3">
                  <pre
                    v-if="formattedRequestBody"
                    class="text-xs font-mono whitespace-pre-wrap break-all leading-relaxed"
                  >{{ formattedRequestBody }}</pre>
                  <div
                    v-else
                    class="text-xs text-muted-foreground/50 italic"
                  >
                    {{ t('ui.noRequestBody') }}
                  </div>
                </div>
              </div>
            </div>

            <!-- ===== 右栏：响应 ===== -->
            <div class="w-1/2 flex flex-col min-h-0">
              <!-- 右栏头 -->
              <div class="px-4 py-1.5 border-b bg-muted/30 flex items-center justify-between shrink-0">
                <div class="flex items-center gap-2 min-w-0">
                  <span class="text-xs font-medium text-muted-foreground">{{ replayResult ? t('ui.response') : t('ui.replayPlan') }}</span>
                  <Badge
                    v-if="plan"
                    variant="secondary"
                    class="text-[10px]"
                  >
                    {{ t('ui.replayNotSent') }}
                  </Badge>
                  <template v-if="replayResult">
                    <Badge
                      :variant="replayResult.status_code < 400 ? 'success' : 'destructive'"
                      class="text-[10px] px-1.5 py-0 h-4"
                    >
                      {{ replayResult.status_code }}
                    </Badge>
                    <span class="text-[11px] text-muted-foreground/60">{{ replayResult.response_time_ms }}ms</span>
                    <span class="text-[11px] text-muted-foreground/60 font-mono truncate">{{ replayResult.provider }}</span>
                  </template>
                </div>
                <button
                  v-if="replayResult"
                  class="p-1 rounded transition-colors text-muted-foreground hover:bg-muted shrink-0"
                  :title="responseCopied ? t('common.copied') : t('ui.copyResponseBody')"
                  @click="copyResponseBody"
                >
                  <Check
                    v-if="responseCopied"
                    class="w-3 h-3 text-green-500"
                  />
                  <Copy
                    v-else
                    class="w-3 h-3"
                  />
                </button>
              </div>
              <!-- 右栏内容 -->
              <div class="flex-1 overflow-y-auto scrollbar-stable">
                <!-- 空状态 -->
                <div
                  v-if="!result && !replayError && !replaying"
                  class="flex flex-col items-center justify-center h-full text-muted-foreground/40 gap-2"
                >
                  <Play class="w-8 h-8" />
                  <span class="max-w-xs text-center text-xs text-muted-foreground">{{ t('ui.replayPreviewHint') }}</span>
                </div>

                <!-- Loading -->
                <div
                  v-else-if="replaying && !replayResult"
                  class="flex items-center justify-center h-full"
                >
                  <Loader2 class="w-6 h-6 animate-spin text-muted-foreground" />
                </div>

                <!-- 错误 -->
                <div
                  v-else-if="replayError"
                  class="px-4 py-4"
                >
                  <div class="rounded-lg bg-red-50 dark:bg-red-900/20 border border-red-200 dark:border-red-800 p-3">
                    <p class="text-sm text-red-600 dark:text-red-400">
                      {{ replayError }}
                    </p>
                  </div>
                </div>

                <div
                  v-else-if="plan"
                  class="p-4 text-xs space-y-4"
                >
                  <p class="text-muted-foreground leading-relaxed">
                    {{ t('ui.replayPreviewHint') }}
                  </p>
                  <div class="space-y-2">
                    <p class="font-medium break-all">
                      {{ plan.target_provider_name }} · {{ formatApiFormat(plan.target_api_format) }}
                    </p>
                    <p class="font-mono break-all">
                      {{ plan.method }} {{ plan.url }}
                    </p>
                    <p class="flex flex-wrap items-center gap-2">
                      <span class="text-muted-foreground">{{ t('ui.model') }}</span>
                      <span class="font-mono break-all">{{ plan.resolved_model }}</span>
                      <Badge variant="outline">
                        {{ formatReplayMode(plan.mode) }}
                      </Badge>
                    </p>
                  </div>
                  <div class="border-t pt-3 space-y-2">
                    <div class="flex items-center justify-between text-muted-foreground">
                      {{ t('ui.requestBody') }}
                      <button
                        v-if="plan.request_body_available"
                        class="p-1 hover:bg-muted rounded"
                        :title="t('ui.copyRequestBody')"
                        @click="copyToClipboard(formattedPlanBody, false)"
                      >
                        <Copy class="w-3 h-3" />
                      </button>
                    </div>
                    <pre
                      v-if="plan.request_body_available"
                      class="bg-muted/30 p-3 rounded whitespace-pre-wrap break-all font-mono text-[11px]"
                    >{{ formattedPlanBody }}</pre>
                    <p
                      v-else
                      class="text-muted-foreground"
                    >
                      {{ t('ui.noRequestBody') }}
                    </p>
                  </div>
                </div>

                <!-- 响应结果 -->
                <template v-if="replayResult">
                  <div
                    v-if="replayResult.mapping"
                    class="border-b"
                  >
                    <div class="px-4 py-2 text-[11px] text-muted-foreground flex flex-col gap-1">
                      <div class="flex flex-wrap items-center gap-2">
                        <span class="font-mono truncate">{{ replayResult.mapping.source_model }}</span>
                        <span class="text-muted-foreground/50">→</span>
                        <span class="font-mono truncate">{{ replayResult.mapping.resolved_model }}</span>
                        <Badge
                          variant="outline"
                          class="text-[10px] px-1.5 py-0 h-4"
                        >
                          {{ formatReplayMode(replayResult.mapping.replay_mode) }}
                        </Badge>
                      </div>
                      <div class="flex flex-wrap gap-2 text-muted-foreground/60">
                        <span>Provider: {{ replayResult.mapping.target_provider }}</span>
                        <span>Endpoint: {{ replayResult.mapping.target_endpoint_id }}</span>
                        <span>Format: {{ formatApiFormat(replayResult.mapping.target_api_format) }}</span>
                      </div>
                      <div
                        v-if="replayResult.mapping.mapping_source && replayResult.mapping.mapping_source !== 'none'"
                        class="text-muted-foreground/50"
                      >
                        {{ formatMappingSource(replayResult.mapping.mapping_source) }}
                      </div>
                    </div>
                  </div>
                  <!-- 响应头（可折叠） -->
                  <div class="border-b">
                    <button
                      class="w-full px-4 py-1.5 flex items-center gap-1.5 text-xs text-muted-foreground hover:bg-muted/30 transition-colors"
                      @click="showResponseHeaders = !showResponseHeaders"
                    >
                      <ChevronRight
                        class="w-3 h-3 transition-transform shrink-0"
                        :class="{ 'rotate-90': showResponseHeaders }"
                      />
                      <span class="font-medium">Headers</span>
                      <span class="text-muted-foreground/60 ml-0.5">({{ responseHeaderCount }})</span>
                    </button>
                    <div
                      v-if="showResponseHeaders"
                      class="px-4 pb-2.5"
                    >
                      <div class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-[11px] font-mono">
                        <template
                          v-for="(value, key) in replayResult.response_headers"
                          :key="key"
                        >
                          <span class="text-muted-foreground/70 text-right select-none">{{ key }}</span>
                          <span class="break-all">{{ value }}</span>
                        </template>
                      </div>
                    </div>
                  </div>
                  <!-- 响应体 -->
                  <div class="border-b">
                    <div class="px-4 py-1.5 flex items-center gap-1.5 text-xs text-muted-foreground">
                      <span class="w-3 h-3 shrink-0" />
                      <span class="font-medium">Body</span>
                      <span
                        v-if="replayResult.url"
                        class="text-muted-foreground/40 font-mono text-[10px] truncate ml-1"
                      >{{ replayResult.url }}</span>
                    </div>
                  </div>
                  <div class="px-4 py-3">
                    <pre class="text-xs font-mono whitespace-pre-wrap break-all leading-relaxed">{{ formattedResponseBody }}</pre>
                  </div>
                </template>
              </div>
            </div>
          </div>
        </Card>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'
import { getErrorMessage } from '@/types/apiError'

import { ref, computed, watch } from 'vue'
import client from '@/api/client'
import { dashboardApi, type ReplayResponse, type RequestDetail } from '@/api/dashboard'
import { getProviderOptions, type ProviderOption } from '@/api/endpoints/providers'
import { getProviderKeys } from '@/api/endpoints/keys'
import type { EndpointAPIKey } from '@/api/endpoints/types'
import { formatApiFormat } from '@/api/endpoints/types/apiFormat'
import { useClipboard } from '@/composables/useClipboard'
import { useEscapeKey } from '@/composables/useEscapeKey'
import Card from '@/components/ui/card.vue'
import Badge from '@/components/ui/badge.vue'
import Button from '@/components/ui/button.vue'
import Separator from '@/components/ui/separator.vue'
import { X, Play, Loader2, ChevronRight, Copy, Check } from 'lucide-vue-next'

const props = defineProps<{
  isOpen: boolean
  requestId: string | null
  detail: RequestDetail | null
}>()

const emit = defineEmits<{
  close: []
}>()

const { t } = useI18n()

const selectedProviderId = ref('')
const selectedKeyId = ref('')
const providers = ref<ProviderOption[]>([])
const keys = ref<EndpointAPIKey[]>([])
const loadingKeys = ref(false)
const replaying = ref(false)
const result = ref<ReplayResponse | null>(null)
const plan = computed(() => result.value?.dry_run ? result.value : null)
const replayResult = computed(() => result.value?.dry_run ? null : result.value)
const formattedPlanBody = computed(() =>
  plan.value?.request_body_available ? JSON.stringify(plan.value.request_body, null, 2) : '',
)
const replayError = ref<string | null>(null)
const showRequestHeaders = ref(false)
const showResponseHeaders = ref(false)
const requestCopied = ref(false)
const responseCopied = ref(false)
const { copyToClipboard } = useClipboard()

// ---- 请求侧数据 ----

const displayRequestHeaders = computed(() => {
  if (!props.detail) return {}
  // 优先显示发送给提供商的请求头，否则显示客户端请求头
  return props.detail.provider_request_headers || props.detail.request_headers || {}
})

const hasRequestHeaders = computed(() => {
  return Object.keys(displayRequestHeaders.value).length > 0
})

const requestHeaderCount = computed(() => {
  return Object.keys(displayRequestHeaders.value).length
})

const formattedRequestBody = computed(() => {
  if (!props.detail?.request_body) return ''
  try {
    return JSON.stringify(props.detail.request_body, null, 2)
  } catch {
    return String(props.detail.request_body)
  }
})

// ---- 响应侧数据 ----

const formattedResponseBody = computed(() => {
  if (!replayResult.value?.response_body) return ''
  try {
    return JSON.stringify(replayResult.value.response_body, null, 2)
  } catch {
    return String(replayResult.value.response_body)
  }
})

const responseHeaderCount = computed(() => {
  if (!replayResult.value?.response_headers) return 0
  return Object.keys(replayResult.value.response_headers).length
})

function formatReplayMode(mode?: string) {
  switch (mode) {
    case 'same_endpoint_reuse':
      return t('ui.reuseTheSameEndpoint')
    case 'same_provider_remap':
      return t('ui.remapWithinTheSameProvider')
    case 'cross_provider_remap':
      return t('ui.remapAcrossProviders')
    default:
      return mode || '-'
  }
}

function formatMappingSource(source?: string) {
  switch (source) {
    case 'original_target_model':
      return t('ui.mappingSourceOriginalTargetModel')
    case 'model_mapping':
      return t('ui.mappingSourceModelMapping')
    case 'none':
      return t('ui.mappingSourceNone')
    default:
      return source ? `映射来源: ${source}` : ''
  }
}

// ---- 生命周期 ----

let generation = 0
let keyGeneration = 0

function clearResult() {
  result.value = null
  replayError.value = null
  showResponseHeaders.value = false
  responseCopied.value = false
}

watch([() => props.isOpen, () => props.requestId], async ([isOpen, requestId], _, onCleanup) => {
  const version = ++generation
  onCleanup(() => { generation++ })
  clearResult()
  replaying.value = false
  loadingKeys.value = false
  selectedProviderId.value = ''
  selectedKeyId.value = ''
  providers.value = []
  keys.value = []
  showRequestHeaders.value = false
  requestCopied.value = false
  if (!isOpen || !requestId) return
  const current = client.captureSession()
  const isCurrent = () => version === generation && current()
  try {
    const options = await getProviderOptions({ routableOnly: true, isCurrent })
    if (isCurrent()) providers.value = options
  } catch (e) {
    if (isCurrent()) replayError.value = getErrorMessage(e, t('ui.replayProvidersUnavailable'))
  }
}, { immediate: true })

async function onProviderChange() {
  const version = generation
  const keyVersion = ++keyGeneration
  const current = client.captureSession()
  const isCurrent = () => version === generation && keyVersion === keyGeneration && current()
  clearResult()
  selectedKeyId.value = ''
  keys.value = []
  loadingKeys.value = false
  if (!selectedProviderId.value) return

  loadingKeys.value = true
  try {
    const allKeys = await getProviderKeys(selectedProviderId.value)
    if (!isCurrent()) return
    keys.value = allKeys.filter(k => k.health_score > 0 || allKeys.length <= 3)
    if (keys.value.length === 0) keys.value = allKeys
  } catch (e) {
    if (isCurrent()) replayError.value = getErrorMessage(e, t('ui.replayKeysUnavailable'))
  } finally {
    if (isCurrent()) loadingKeys.value = false
  }
}

async function doReplay() {
  if (!props.requestId || replaying.value || loadingKeys.value) return

  const version = generation
  const current = client.captureSession()
  const isCurrent = () => version === generation && current()
  replaying.value = true
  clearResult()
  try {
    const params: Record<string, string> = {}
    if (selectedProviderId.value) params.provider_id = selectedProviderId.value
    if (selectedKeyId.value) params.api_key_id = selectedKeyId.value
    const response = await dashboardApi.replayRequest(
      props.requestId,
      Object.keys(params).length > 0 ? params : undefined,
    )
    if (isCurrent()) result.value = response
  } catch (e) {
    if (isCurrent()) replayError.value = getErrorMessage(e, t('ui.replayPreviewFailed'))
  } finally {
    if (isCurrent()) replaying.value = false
  }
}

function copyRequestBody() {
  if (!formattedRequestBody.value) return
  copyToClipboard(formattedRequestBody.value, false)
  requestCopied.value = true
  setTimeout(() => { requestCopied.value = false }, 2000)
}

function copyResponseBody() {
  if (!replayResult.value) return
  copyToClipboard(formattedResponseBody.value, false)
  responseCopied.value = true
  setTimeout(() => { responseCopied.value = false }, 2000)
}

function handleClose() {
  emit('close')
}

useEscapeKey(() => {
  if (props.isOpen) handleClose()
}, { disableOnInput: true, once: false })

</script>

<style scoped>
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}
</style>

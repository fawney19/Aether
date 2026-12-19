<template>
  <Dialog
    :model-value="open"
    :title="model ? t('ui.manageProvidersInBulkValue', { name: model.display_name }) : t('ui.manageProvidersInBulk')"
    :description="t('ui.selectedProvidersAreLinkedToTheModelDeselectingAProvider')"
    :icon="Server"
    size="2xl"
    @update:model-value="handleBatchAddProvidersDialogUpdate"
  >
    <template #default>
      <div class="space-y-4">
        <!-- 搜索栏 -->
        <div class="flex items-center gap-2">
          <div class="flex-1 relative">
            <Search class="absolute left-2.5 top-1/2 -translate-y-1/2 w-4 h-4 text-muted-foreground" />
            <Input
              v-model="batchProviderSearchQuery"
              :placeholder="t('ui.searchProviders')"
              class="pl-8 h-9"
            />
          </div>
        </div>

        <!-- 单列提供商列表 -->
        <div class="border rounded-lg overflow-hidden">
          <div class="max-h-96 overflow-y-auto">
            <div
              v-if="loadingProviderOptions || loadingMappings"
              class="flex items-center justify-center py-12"
            >
              <Loader2 class="w-6 h-6 animate-spin text-primary" />
            </div>

            <div
              v-else-if="providerOptionsFailed || mappingsFailed"
              role="alert"
              class="flex flex-col items-center gap-3 py-10 text-sm text-muted-foreground"
            >
              <span>{{ mappingsFailed ? t('ui.failedToLoadLinkedProviders') : t('ui.failedToLoadProviders') }}</span>
              <Button
                variant="outline"
                @click="retryLoading"
              >
                {{ t('ui.refresh') }}
              </Button>
            </div>

            <template v-else>
              <!-- 提供商组 -->
              <div v-if="filteredBatchProviders.length > 0">
                <div
                  class="flex items-center justify-between px-3 py-2 bg-muted sticky top-0 z-10"
                >
                  <div class="flex items-center gap-2">
                    <span class="text-xs font-medium">{{ t('nav.providers') }}</span>
                    <span class="text-xs text-muted-foreground">({{ filteredBatchProviders.length }})</span>
                  </div>
                  <button
                    type="button"
                    class="text-xs text-primary hover:underline shrink-0"
                    :disabled="selectionBlocked"
                    @click="toggleAllBatchProviders"
                  >
                    {{ isAllBatchProvidersSelected ? t('ui.deselectAll') : t('ui.selectAll') }}
                  </button>
                </div>
                <div class="space-y-1 p-2">
                  <div
                    v-for="provider in filteredBatchProviders"
                    :key="provider.id"
                    class="flex items-center gap-2 px-2 py-1.5 rounded hover:bg-muted cursor-pointer"
                    :data-testid="`provider-option-${provider.id}`"
                    @click="toggleBatchProviderSelection(provider.id)"
                  >
                    <div
                      class="w-4 h-4 border rounded flex items-center justify-center shrink-0"
                      :class="isBatchProviderSelected(provider.id) ? 'bg-primary border-primary' : ''"
                    >
                      <Check
                        v-if="isBatchProviderSelected(provider.id)"
                        class="w-3 h-3 text-primary-foreground"
                      />
                    </div>
                    <div class="flex-1 min-w-0">
                      <p class="text-sm font-medium truncate">
                        {{ provider.name }}
                      </p>
                    </div>
                    <Badge
                      :variant="provider.is_active ? 'outline' : 'secondary'"
                      :class="provider.is_active ? 'text-green-600 border-green-500/60' : ''"
                      class="text-xs shrink-0"
                    >
                      {{ provider.is_active ? t('ui.activee85e590') : t('ui.disable4e6fd0e') }}
                    </Badge>
                  </div>
                </div>
              </div>

              <!-- 空状态 -->
              <div
                v-if="filteredBatchProviders.length === 0"
                class="flex flex-col items-center justify-center py-12 text-muted-foreground"
              >
                <Building2 class="w-10 h-10 mb-2 opacity-30" />
                <p class="text-sm">
                  {{ batchProviderSearchQuery ? t('ui.noMatchingResults') : t('ui.noProvidersAvailable') }}
                </p>
              </div>
            </template>
          </div>
        </div>
      </div>
    </template>
    <template #footer>
      <div class="flex items-center justify-between w-full">
        <p class="text-xs text-muted-foreground">
          {{ hasBatchProviderChanges ? t('ui.valueChangesToSave', { count: batchProviderPendingChangesCount }) : '' }}
        </p>
        <div class="flex items-center gap-2">
          <Button
            :disabled="!hasBatchProviderChanges || selectionBlocked"
            @click="saveBatchProviderChanges"
          >
            <Loader2
              v-if="submittingBatchProviders"
              class="w-4 h-4 mr-1 animate-spin"
            />
            {{ submittingBatchProviders ? t('ui.saving') : t('ui.save') }}
          </Button>
          <Button
            variant="outline"
            :disabled="submittingBatchProviders"
            @click="closeBatchAddProvidersDialog"
          >
            {{ t('ui.close') }}
          </Button>
        </div>
      </div>
    </template>
  </Dialog>
</template>

<script setup lang="ts">
import client from '@/api/client'
import { deleteProviderModelMappings } from '@/api/endpoints/models'
import { useI18n } from '@/i18n'

import { computed, ref, watch } from 'vue'
import { Building2, Check, Loader2, Search, Server } from 'lucide-vue-next'
import { Badge, Button, Dialog, Input } from '@/components/ui'
import { batchAssignToProviders, type GlobalModelResponse } from '@/api/globalModels'
import { getProviderOptions, type ProviderOption } from '@/api/endpoints/providers'
import { useToast } from '@/composables/useToast'
import { parseApiError } from '@/utils/errorParser'

/**
 * 批量管理某个全局模型关联的提供商：勾选即关联、取消勾选即移除。
 * 打开时按 linkedProviders 初始化勾选，保存完成后通知父组件刷新。
 */
const props = defineProps<{
  open: boolean
  model: GlobalModelResponse | null
  linkedProviders: Array<{ id: string; model_id?: string | null }>
  loadingMappings?: boolean
  mappingsFailed?: boolean
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
  retryMappings: []
}>()

const { t } = useI18n()

const { success, error: showError } = useToast()

let revision = 0
const submittingBatchProviders = ref(false)
const providerOptions = ref<ProviderOption[]>([])
const loadingProviderOptions = ref(false)
const providerOptionsFailed = ref(false)
const selectionBlocked = computed(() => submittingBatchProviders.value || loadingProviderOptions.value
  || providerOptionsFailed.value || props.loadingMappings || props.mappingsFailed)

// 单列勾选模式所需状态
const batchProviderSearchQuery = ref('')

const selectedBatchProviderIds = ref<Set<string>>(new Set())

const initialBatchProviderIds = ref<Set<string>>(new Set())

// 过滤后的提供商列表
const filteredBatchProviders = computed(() => {
  const query = batchProviderSearchQuery.value.toLowerCase().trim()
  return providerOptions.value.filter(p => {
    if (query && !p.name.toLowerCase().includes(query)) {
      return false
    }
    return true
  })
})

// 检查提供商是否已选中
function isBatchProviderSelected(providerId: string): boolean {
  return selectedBatchProviderIds.value.has(providerId)
}

// 是否全选
const isAllBatchProvidersSelected = computed(() => {
  if (filteredBatchProviders.value.length === 0) return false
  return filteredBatchProviders.value.every(p => isBatchProviderSelected(p.id))
})

// 计算待添加的提供商
const batchProvidersToAdd = computed(() => {
  const toAdd: string[] = []
  for (const id of selectedBatchProviderIds.value) {
    if (!initialBatchProviderIds.value.has(id)) {
      toAdd.push(id)
    }
  }
  return toAdd
})

// 计算待移除的提供商
const batchProvidersToRemove = computed(() => {
  const toRemove: string[] = []
  for (const id of initialBatchProviderIds.value) {
    if (!selectedBatchProviderIds.value.has(id)) {
      toRemove.push(id)
    }
  }
  return toRemove
})

// 是否有变更
const hasBatchProviderChanges = computed(() => {
  return batchProvidersToAdd.value.length > 0 || batchProvidersToRemove.value.length > 0
})

// 待变更数量
const batchProviderPendingChangesCount = computed(() => {
  return batchProvidersToAdd.value.length + batchProvidersToRemove.value.length
})

// 切换提供商选择
function toggleBatchProviderSelection(providerId: string) {
  if (selectionBlocked.value) return
  if (selectedBatchProviderIds.value.has(providerId)) {
    selectedBatchProviderIds.value.delete(providerId)
  } else {
    selectedBatchProviderIds.value.add(providerId)
  }
  selectedBatchProviderIds.value = new Set(selectedBatchProviderIds.value)
}

// 全选/取消全选
function toggleAllBatchProviders() {
  if (selectionBlocked.value) return
  const allIds = filteredBatchProviders.value.map(p => p.id)
  if (isAllBatchProvidersSelected.value) {
    for (const id of allIds) {
      selectedBatchProviderIds.value.delete(id)
    }
  } else {
    for (const id of allIds) {
      selectedBatchProviderIds.value.add(id)
    }
  }
  selectedBatchProviderIds.value = new Set(selectedBatchProviderIds.value)
}

// Reconcile a parent refresh with pending edits. A request can commit part of
// a batch even if the connection closes before its response reaches the UI.
function syncBatchProviderSelection() {
  if (!props.open || props.loadingMappings || props.mappingsFailed) return
  const actual = new Set(props.linkedProviders.map(p => p.id))
  const desired = new Set(actual)
  for (const id of batchProvidersToAdd.value) desired.add(id)
  for (const id of batchProvidersToRemove.value) desired.delete(id)
  initialBatchProviderIds.value = actual
  selectedBatchProviderIds.value = desired
}

async function saveBatchProviderChanges() {
  if (!hasBatchProviderChanges.value || selectionBlocked.value || !props.model) return

  const session = revision
  const modelId = props.model.id
  const current = client.captureSession()
  const active = () => session === revision && current() && props.open && props.model?.id === modelId
  const additions = batchProvidersToAdd.value
  const removed = new Set(batchProvidersToRemove.value)
  const mappings = props.linkedProviders.flatMap(provider => removed.has(provider.id) && provider.model_id
    ? [{ provider_id: provider.id, model_id: provider.model_id }] : [])
  submittingBatchProviders.value = true
  try {
    let totalSuccess = 0
    const allErrors: string[] = []
    if (mappings.length) {
      const result = await deleteProviderModelMappings(mappings)
      if (!active()) return
      totalSuccess += result.success_count
      allErrors.push(...result.failed.map(row => row.error))
      const failed = new Set(result.failed.map(row => row.id))
      for (const item of mappings) {
        if (!failed.has(item.model_id)) initialBatchProviderIds.value.delete(item.provider_id)
      }
    }
    if (mappings.length !== removed.size) allErrors.push(t('ui.failedToRemove'))

    if (additions.length) {
      const result = await batchAssignToProviders(modelId, {
        provider_ids: additions,
        create_models: true,
      })
      if (!active()) return
      totalSuccess += result.success.length
      for (const row of result.success) initialBatchProviderIds.value.add(row.provider_id)
      allErrors.push(...result.errors.map(row => row.error))
    }

    if (totalSuccess > 0) {
      success(t('ui.successfullyProcessedValueProviders', { count: totalSuccess }))
    }

    if (allErrors.length > 0) {
      showError(t('ui.someOperationsFailedValueValue', { value: allErrors.slice(0, 3).join(', '), count: allErrors.length > 3 ? '...' : '' }), t('ui.warning'))
    }

    emit('saved')
    if (!allErrors.length) closeBatchAddProvidersDialog()
  } catch (err: unknown) {
    if (!active()) return
    emit('saved')
    showError(parseApiError(err, t('ui.failedToSave')), t('ui.error'))
  } finally {
    if (session === revision) submittingBatchProviders.value = false
  }
}

async function loadProviderOptions() {
  const session = revision
  const isCurrent = () => session === revision && props.open
  loadingProviderOptions.value = true
  providerOptionsFailed.value = false
  try {
    const rows = await getProviderOptions({ isCurrent })
    if (isCurrent()) providerOptions.value = rows
  } catch (err: unknown) {
    if (!isCurrent()) return
    providerOptionsFailed.value = true
    showError(parseApiError(err, t('ui.failedToLoadProviders')), t('ui.error'))
  } finally {
    if (isCurrent()) loadingProviderOptions.value = false
  }
}

function retryLoading() {
  if (providerOptionsFailed.value) void loadProviderOptions()
  if (props.mappingsFailed) emit('retryMappings')
}

// 处理批量添加 Provider 对话框关闭事件
function handleBatchAddProvidersDialogUpdate(value: boolean) {
  // 只有在不处于提交状态时才允许关闭
  if (!value && submittingBatchProviders.value) {
    return
  }
  emit('update:open', value)
}

// 关闭批量添加对话框
function closeBatchAddProvidersDialog() {
  emit('update:open', false)
}

watch([() => props.open, () => props.model?.id], ([open, modelId]) => {
  revision++
  batchProviderSearchQuery.value = ''
  selectedBatchProviderIds.value = new Set()
  initialBatchProviderIds.value = new Set()
  submittingBatchProviders.value = false
  providerOptions.value = []
  if (!open || !modelId) return
  syncBatchProviderSelection()
  void loadProviderOptions()
}, { immediate: true })

watch([() => props.linkedProviders, () => props.loadingMappings, () => props.mappingsFailed], syncBatchProviderSelection)
</script>

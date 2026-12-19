<template>
  <Dialog
    :model-value="open"
    :title="providerName ? t('ui.manageModelsInBulkValue', { name: providerName }) : t('ui.manageModelsInBulk')"
    :description="t('ui.selectedModelsAreLinkedToThisProviderDeselectingAModel')"
    :icon="Layers"
    size="2xl"
    @update:model-value="handleDialogUpdate"
  >
    <template #default>
      <div class="space-y-4">
        <!-- 搜索栏 -->
        <div class="flex items-center gap-2">
          <div class="flex-1 relative">
            <Search class="absolute left-2.5 top-1/2 -translate-y-1/2 w-4 h-4 text-muted-foreground" />
            <Input
              v-model="searchQuery"
              :placeholder="t('ui.searchModelscd01488')"
              class="pl-8 h-9"
            />
          </div>
          <DropdownMenu :modal="false">
            <DropdownMenuTrigger as-child>
              <Button
                variant="ghost"
                size="icon"
                class="h-9 w-9 shrink-0"
                :disabled="selectionBlocked || loadingProviderKeys || fetchingAutoMatchedModels || providerKeys.length === 0"
                :title="autoMatchButtonTitle"
                :aria-label="t('ui.matchByKey')"
              >
                <Loader2
                  v-if="loadingProviderKeys || fetchingAutoMatchedModels"
                  class="w-4 h-4 animate-spin"
                />
                <ListChecks
                  v-else
                  class="w-4 h-4"
                />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              align="end"
              class="w-72 max-h-80 overflow-y-auto"
            >
              <DropdownMenuItem
                v-for="key in providerKeys"
                :key="key.id"
                class="flex-col items-start gap-0.5"
                :disabled="selectionBlocked || fetchingAutoMatchedModels"
                @select="applyAutoMatchFromKey(key)"
              >
                <span class="w-full truncate font-medium">
                  {{ getAutoMatchKeyLabel(key) }}
                </span>
                <span
                  v-if="getAutoMatchKeyDetail(key)"
                  class="w-full truncate text-xs text-muted-foreground"
                >
                  {{ getAutoMatchKeyDetail(key) }}
                </span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          <Button
            variant="outline"
            size="sm"
            class="shrink-0 gap-1.5"
            data-testid="batch-assign-create-model"
            :disabled="selectionBlocked"
            @click="openCreateModelDialog"
          >
            <Plus class="w-4 h-4" /> {{ t('ui.createModel') }}
          </Button>
        </div>

        <!-- 模型列表 -->
        <div class="border rounded-lg overflow-hidden">
          <div class="max-h-96 overflow-y-auto">
            <div
              v-if="loadingGlobalModels || loadingMappings"
              class="flex items-center justify-center py-12"
            >
              <Loader2 class="w-6 h-6 animate-spin text-primary" />
            </div>

            <div
              v-else-if="mappingsFailed || catalogFailed"
              class="flex flex-col items-center gap-3 py-10 text-sm text-muted-foreground"
              role="alert"
            >
              <span>{{ mappingsFailed ? t('ui.failedToLoadLinkedModels') : t('ui.failedToLoadGlobalModels') }}</span>
              <Button
                variant="outline"
                @click="retrySelection"
              >
                {{ t('ui.refresh') }}
              </Button>
            </div>

            <template v-else>
              <!-- 全局模型列表 -->
              <div v-if="filteredGlobalModels.length > 0">
                <div
                  class="flex items-center justify-between px-3 py-2 bg-muted sticky top-0 z-10"
                >
                  <div class="flex items-center gap-2">
                    <span class="text-xs font-medium">{{ t('ui.globalModel') }}</span>
                    <span class="text-xs text-muted-foreground">({{ filteredGlobalModels.length }})</span>
                  </div>
                  <button
                    v-if="filteredGlobalModels.length > 0"
                    type="button"
                    class="text-xs text-primary hover:underline shrink-0"
                    :disabled="selectionBlocked"
                    @click.stop="toggleAllGlobalModels"
                  >
                    {{ isAllGlobalModelsSelected ? t('ui.deselectAll') : t('ui.selectAll') }}
                  </button>
                </div>
                <div class="space-y-1 p-2">
                  <div
                    v-for="model in filteredGlobalModels"
                    :key="model.id"
                    class="flex items-center gap-2 px-2 py-1.5 rounded hover:bg-muted cursor-pointer"
                    :data-testid="`batch-assign-model-${model.id}`"
                    @click="toggleGlobalModelSelection(model.id)"
                  >
                    <div
                      class="w-4 h-4 border rounded flex items-center justify-center shrink-0"
                      :class="isGlobalModelSelected(model.id) ? 'bg-primary border-primary' : ''"
                    >
                      <Check
                        v-if="isGlobalModelSelected(model.id)"
                        class="w-3 h-3 text-primary-foreground"
                      />
                    </div>
                    <div class="flex-1 min-w-0">
                      <p class="text-sm font-medium truncate">
                        {{ model.display_name }}
                      </p>
                      <p class="text-xs text-muted-foreground truncate font-mono">
                        {{ model.name }}
                      </p>
                    </div>
                  </div>
                </div>
              </div>

              <!-- 空状态 -->
              <div
                v-if="filteredGlobalModels.length === 0"
                class="flex flex-col items-center justify-center py-12 text-muted-foreground"
              >
                <Layers class="w-10 h-10 mb-2 opacity-30" />
                <p class="text-sm">
                  {{ searchQuery ? t('ui.noMatchingResults') : t('ui.noGlobalModelsAvailable') }}
                </p>
                <p class="text-xs mt-1">
                  {{ t('ui.createAGlobalModelInTheModelCatalogFirst') }}
                </p>
              </div>
            </template>
          </div>
        </div>
      </div>

      <!-- 创建统一模型对话框（嵌套，创建成功后刷新下方模型列表）
           注意：不使用 v-if 挂载，GlobalModelFormDialog 依赖 open 变化来加载模型目录 -->
      <GlobalModelFormDialog
        :open="createModelDialogOpen"
        :z-index="70"
        @update:open="createModelDialogOpen = $event"
        @success="handleGlobalModelCreated"
      />
    </template>
    <template #footer>
      <div class="flex items-center justify-between w-full">
        <p class="text-xs text-muted-foreground">
          {{ hasChanges ? t('ui.valueChangesToSave', { count: pendingChangesCount }) : '' }}
        </p>
        <div class="flex items-center gap-2">
          <Button
            :disabled="!hasChanges || selectionBlocked || fetchingAutoMatchedModels"
            @click="handleSave"
          >
            <Loader2
              v-if="saving"
              class="w-4 h-4 mr-1 animate-spin"
            />
            {{ saving ? t('ui.saving') : t('ui.save') }}
          </Button>
          <Button
            variant="outline"
            :disabled="saving"
            @click="handleClose"
          >
            {{ t('ui.close') }}
          </Button>
        </div>
      </div>
    </template>
  </Dialog>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'

import { ref, computed, watch } from 'vue'
import { Layers, Loader2, Search, Check, ListChecks, Plus } from 'lucide-vue-next'
import Dialog from '@/components/ui/dialog/Dialog.vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import GlobalModelFormDialog from '@/features/models/components/GlobalModelFormDialog.vue'
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useDiscardConfirm } from '@/composables/useDiscardConfirm'
import { parseApiError } from '@/utils/errorParser'
import client from '@/api/client'
import { useUpstreamModelsCache } from '../composables/useUpstreamModelsCache'
import {
  getGlobalModelOptions,
  type GlobalModelOption
} from '@/api/endpoints/globalModels'
import {
  getProviderModels,
  getProviderKeys,
  batchAssignModelsToProvider,
  deleteProviderModelMappings,
  type Model,
  type EndpointAPIKey
} from '@/api/endpoints'

type AutoMatchKey = Pick<EndpointAPIKey, 'id' | 'name' | 'api_key_masked'>

interface Props {
  open: boolean
  providerId: string
  providerName?: string
}

const props = defineProps<Props>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  'changed': []
}>()

const { t } = useI18n()

interface AutoMatchKeyLike {
  id: string
  name?: string | null
  api_key_masked?: string | null
}

const { error: showError, success, warning: showWarning } = useToast()
const { confirmDiscard } = useDiscardConfirm(() => hasChanges.value)
const { fetchModels: fetchCachedModels } = useUpstreamModelsCache()

// 状态
const loadingGlobalModels = ref(false)
const loadingMappings = ref(false)
const mappingsFailed = ref(false)
const catalogFailed = ref(false)
let selectionReady = false
let revision = 0
const loadingProviderKeys = ref(false)
const saving = ref(false)
const fetchingAutoMatchedModels = ref(false)
const selectionBlocked = computed(() => saving.value || loadingMappings.value || loadingGlobalModels.value
  || mappingsFailed.value || catalogFailed.value)
// 创建统一模型对话框是否打开（嵌套在本弹窗内）
const createModelDialogOpen = ref(false)

// 数据
const allGlobalModels = ref<GlobalModelOption[]>([])
const existingModels = ref<Model[]>([])
const providerKeys = ref<AutoMatchKey[]>([])

// 选择状态（本地状态，保存时才提交）
const selectedGlobalModelIds = ref<Set<string>>(new Set())

// 初始状态（用于计算变更）
const initialGlobalModelIds = ref<Set<string>>(new Set())

// 搜索状态
const searchQuery = ref('')

const autoMatchButtonTitle = computed(() => {
  if (loadingProviderKeys.value) return t('ui.loadingKeysdb73a97')
  if (providerKeys.value.length === 0) return t('ui.noKeysAvailableForMatching')
  return t('ui.selectAKeyToMatchGlobalModelsWithTheSame')
})

// 已关联的全局模型 ID 集合（从已有数据计算）
const existingGlobalModelIds = computed(() => {
  return new Set(
    existingModels.value
      .map(m => m.global_model_id)
  )
})

function globalModelMatchesQuery(model: GlobalModelOption, query: string): boolean {
  if (!query) return true
  return model.name.toLowerCase().includes(query) || model.display_name.toLowerCase().includes(query)
}

function compareGlobalModelsByName(left: GlobalModelOption, right: GlobalModelOption): number {
  const nameA = (left.display_name || left.name || '').toLowerCase()
  const nameB = (right.display_name || right.name || '').toLowerCase()
  return nameA.localeCompare(nameB)
}

// 仅将已保存关联且仍勾选的模型置顶，未保存的新勾选保持名称排序
const filteredGlobalModels = computed(() => {
  const query = searchQuery.value.toLowerCase().trim()
  const selectedIds = selectedGlobalModelIds.value
  const isPinned = (model: GlobalModelOption) => (
    initialGlobalModelIds.value.has(model.id) && selectedIds.has(model.id)
  )
  const matched = allGlobalModels.value.filter(model => globalModelMatchesQuery(model, query))
  const pinned = matched
    .filter(isPinned)
    .sort(compareGlobalModelsByName)
  const rest = matched
    .filter(model => !isPinned(model))
    .sort(compareGlobalModelsByName)
  return [...pinned, ...rest]
})

// 全局模型是否全选
const isAllGlobalModelsSelected = computed(() => {
  if (filteredGlobalModels.value.length === 0) return false
  return filteredGlobalModels.value.every(m => isGlobalModelSelected(m.id))
})

// 检查全局模型是否已选中
function isGlobalModelSelected(globalModelId: string): boolean {
  return selectedGlobalModelIds.value.has(globalModelId)
}

// 计算待添加的全局模型
const globalModelsToAdd = computed(() => {
  const toAdd: string[] = []
  for (const id of selectedGlobalModelIds.value) {
    if (!initialGlobalModelIds.value.has(id)) {
      toAdd.push(id)
    }
  }
  return toAdd
})

// 计算待移除的全局模型
const globalModelsToRemove = computed(() => {
  const toRemove: string[] = []
  for (const id of initialGlobalModelIds.value) {
    if (!selectedGlobalModelIds.value.has(id)) {
      toRemove.push(id)
    }
  }
  return toRemove
})

// 是否有变更
const hasChanges = computed(() => {
  return globalModelsToAdd.value.length > 0 ||
    globalModelsToRemove.value.length > 0
})

// 待变更数量
const pendingChangesCount = computed(() => {
  return globalModelsToAdd.value.length +
    globalModelsToRemove.value.length
})

// 切换全局模型选择
function toggleGlobalModelSelection(id: string) {
  if (selectionBlocked.value) return
  if (selectedGlobalModelIds.value.has(id)) {
    selectedGlobalModelIds.value.delete(id)
  } else {
    selectedGlobalModelIds.value.add(id)
  }
  selectedGlobalModelIds.value = new Set(selectedGlobalModelIds.value)
}

// 全选/取消全选全局模型
function toggleAllGlobalModels() {
  if (selectionBlocked.value) return
  const allIds = filteredGlobalModels.value.map(m => m.id)
  if (isAllGlobalModelsSelected.value) {
    for (const id of allIds) {
      selectedGlobalModelIds.value.delete(id)
    }
  } else {
    for (const id of allIds) {
      selectedGlobalModelIds.value.add(id)
    }
  }
  selectedGlobalModelIds.value = new Set(selectedGlobalModelIds.value)
}

function normalizeModelName(name: string | null | undefined): string {
  return (name || '').trim()
}

function getAutoMatchKeyLabel(key: AutoMatchKeyLike): string {
  return key.name || key.api_key_masked || key.id.slice(0, 8)
}

function getAutoMatchKeyDetail(key: AutoMatchKeyLike): string {
  if (key.name && key.api_key_masked) return key.api_key_masked
  return key.name ? key.id.slice(0, 8) : ''
}

async function applyAutoMatchFromKey(key: AutoMatchKey) {
  if (!props.providerId || !key || fetchingAutoMatchedModels.value || selectionBlocked.value) return

  const session = revision
  const current = client.captureSession()
  fetchingAutoMatchedModels.value = true
  try {
    const result = await fetchCachedModels(props.providerId, key.id, true)
    if (session !== revision || !props.open || !current()) return

    if (result.warning) {
      showWarning(t('providers.migration.someFormatsCouldNotBe4b64a3', { value: String(result.warning) }))
    }

    if (result.models.length === 0) {
      if (result.error) {
        showError(result.error, t('ui.failedToFetchUpstreamModels'))
      } else {
        showWarning(t('ui.thisKeyReturnedNoAvailableModels'))
      }
      return
    }

    const upstreamModelIds = new Set(
      result.models
        .map(model => normalizeModelName(model.id))
        .filter(Boolean)
    )
    const matchedGlobalModelIds = allGlobalModels.value
      .filter(model => upstreamModelIds.has(normalizeModelName(model.name)))
      .map(model => model.id)

    if (matchedGlobalModelIds.length === 0) {
      showWarning(t('ui.noGlobalModelsMatchThisKeyUpstreamModelIds'))
      return
    }

    const nextSelected = new Set(selectedGlobalModelIds.value)
    let newlySelectedCount = 0
    for (const id of matchedGlobalModelIds) {
      if (!nextSelected.has(id)) {
        newlySelectedCount++
      }
      nextSelected.add(id)
    }
    selectedGlobalModelIds.value = nextSelected
    searchQuery.value = ''

    if (newlySelectedCount > 0) {
      success(t('providers.migration.selectedMatchingModelsFor0d8ce1', { value: String(getAutoMatchKeyLabel(key)), value_2: String(matchedGlobalModelIds.length) }))
    } else {
      success(t('providers.migration.matchingModelsAreAlreadySelected529aca', { value: String(matchedGlobalModelIds.length) }))
    }
  } catch (err: unknown) {
    if (session !== revision || !current()) return
    showError(parseApiError(err, t('ui.failedToMatchModelsAutomatically')), t('ui.error'))
  } finally {
    if (session === revision) fetchingAutoMatchedModels.value = false
  }
}

// 打开"创建统一模型"对话框
function openCreateModelDialog() {
  createModelDialogOpen.value = true
}

// 统一模型创建成功：刷新下方全局模型列表，便于直接勾选新模型
async function handleGlobalModelCreated() {
  await loadGlobalModels()
}

// 处理关闭
async function handleClose() {
  if (saving.value) return
  if (!(await confirmDiscard())) return
  emit('update:open', false)
}

// 处理对话框状态变更
async function handleDialogUpdate(value: boolean) {
  if (!value && (saving.value || !(await confirmDiscard()))) return
  emit('update:open', value)
}

// 保存变更
async function handleSave() {
  if (!hasChanges.value || selectionBlocked.value || fetchingAutoMatchedModels.value) return

  const owner = props.providerId
  const current = client.captureSession()
  const session = revision
  const active = () => session === revision && current() && props.open && props.providerId === owner
  const removed = new Set(globalModelsToRemove.value)
  const additions = globalModelsToAdd.value
  const items = existingModels.value
    .filter(row => row.global_model_id && removed.has(row.global_model_id))
    .map(row => ({ provider_id: owner, model_id: row.id }))
  saving.value = true
  try {
    let totalSuccess = 0
    const allErrors: string[] = []

    if (items.length) {
      const result = await deleteProviderModelMappings(items)
      if (!active()) return
      totalSuccess += result.success_count
      allErrors.push(...result.failed.map(row => row.error))
    }
    if (additions.length) {
      const result = await batchAssignModelsToProvider(owner, additions)
      if (!active()) return
      totalSuccess += result.success.length
      allErrors.push(...result.errors.map(row => row.error))
    }

    if (totalSuccess > 0) {
      success(t('providers.migration.processedModelsSuccessfullyef5475', { value: String(totalSuccess) }))
    }

    if (allErrors.length > 0) {
      showError(t('providers.migration.someOperationsFailed6e0167', { value: String(allErrors.slice(0, 3).join(', ')), value_2: String(allErrors.length > 3 ? '...' : '') }), t('ui.warning'))
      await reconcileMappings(session)
      return
    }

    emit('changed')
    emit('update:open', false)
  } catch (err: unknown) {
    if (!active()) return
    showError(parseApiError(err, t('ui.failedToSave')), t('ui.error'))
    await reconcileMappings(session)
  } finally {
    if (revision === session) saving.value = false
  }
}

// Reload the committed state after a partial result. Keep the user's intended
// selection, so a retry only sends the remaining differences.
async function reconcileMappings(session: number) {
  await loadExistingModels(session)
  if (revision !== session || !props.open) return
  emit('changed')
}

function retrySelection() {
  if (mappingsFailed.value) void loadExistingModels(revision)
  if (catalogFailed.value) void loadGlobalModels()
}

watch(
  [() => props.open, () => props.providerId],
  async ([open, providerId]) => {
    const session = ++revision
    selectionReady = false
    catalogFailed.value = false
    mappingsFailed.value = false
    searchQuery.value = ''
    selectedGlobalModelIds.value = new Set()
    initialGlobalModelIds.value = new Set()
    providerKeys.value = []
    existingModels.value = []
    allGlobalModels.value = []
    saving.value = false
    fetchingAutoMatchedModels.value = false
    createModelDialogOpen.value = false
    if (!open || !providerId) return
    await Promise.all([loadGlobalModels(session), loadExistingModels(session), loadProviderKeys(session)])
  },
  { immediate: true },
)

async function loadGlobalModels(session = revision) {
  try {
    loadingGlobalModels.value = true
    catalogFailed.value = false
    const isCurrent = () => session === revision
    const models = await getGlobalModelOptions({ isCurrent })
    if (isCurrent()) allGlobalModels.value = models
  } catch (err: unknown) {
    if (session !== revision) return
    catalogFailed.value = true
    showError(parseApiError(err, t('ui.failedToLoadGlobalModels')), t('ui.error'))
  } finally {
    if (session === revision) loadingGlobalModels.value = false
  }
}

async function loadExistingModels(session: number) {
  try {
    loadingMappings.value = true
    mappingsFailed.value = false
    const rows = await getProviderModels(props.providerId)
    if (session !== revision) return
    existingModels.value = rows
    // The optional key list can arrive later. Never let it reset edits.
    const linked = [...existingGlobalModelIds.value].filter((id): id is string => !!id)
    initialGlobalModelIds.value = new Set(linked)
    if (!selectionReady) selectedGlobalModelIds.value = new Set(linked)
    selectionReady = true
  } catch (err: unknown) {
    if (session !== revision) return
    mappingsFailed.value = true
    showError(parseApiError(err, t('ui.failedToLoadLinkedModels')), t('ui.error'))
  } finally {
    if (session === revision) loadingMappings.value = false
  }
}

async function loadProviderKeys(session: number) {
  try {
    loadingProviderKeys.value = true
    const rows = await getProviderKeys(props.providerId)
    if (session === revision) providerKeys.value = rows
  } catch (err: unknown) {
    if (session !== revision) return
    providerKeys.value = []
    showError(parseApiError(err, t('ui.failedToLoadKeys')), t('ui.error'))
  } finally {
    if (session === revision) loadingProviderKeys.value = false
  }
}
</script>

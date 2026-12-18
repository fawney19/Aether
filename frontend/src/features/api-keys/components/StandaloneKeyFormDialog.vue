<template>
  <Dialog
    :model-value="isOpen"
    size="2xl"
    @update:model-value="handleDialogUpdate"
  >
    <template #header>
      <div class="border-b border-border px-6 py-4">
        <div class="flex items-center gap-3">
          <div
            class="flex h-9 w-9 items-center justify-center rounded-lg bg-primary/10 flex-shrink-0"
          >
            <Plus
              v-if="!isEditMode"
              class="h-5 w-5 text-primary"
            />
            <SquarePen
              v-else
              class="h-5 w-5 text-primary"
            />
          </div>
          <div class="flex-1 min-w-0">
            <h3 class="text-lg font-semibold text-foreground leading-tight">
              {{ isEditMode ? t('ui.editStandaloneBalanceApiKey') : t('ui.createStandaloneBalanceApiKey') }}
            </h3>
            <p class="text-xs text-muted-foreground">
              {{ isEditMode ? t('ui.editTheKeyNameExpirationAndAccessRestrictions') : t('ui.provideApiAccessWithoutRegistrationWithAnInitialBalanceOr') }}
            </p>
          </div>
        </div>
      </div>
    </template>

    <form @submit.prevent="handleSubmit">
      <div class="space-y-5">
        <section class="space-y-4">
          <div class="flex items-center gap-2 border-b border-border/60 pb-2">
            <span class="text-sm font-medium">{{ t('ui.basicSettings') }}</span>
          </div>

          <div class="grid gap-4 md:grid-cols-2">
            <div class="space-y-2 md:col-span-2">
              <Label
                for="form-name"
                class="text-sm font-medium"
              >{{ t('ui.keyName') }}</Label>
              <Input
                id="form-name"
                v-model="form.name"
                type="text"
                :placeholder="t('ui.eGDedicatedKeyForUserA')"
                class="h-10"
              />
            </div>

            <div class="space-y-2">
              <Label class="text-sm font-medium">{{ t('poolQuota.claudeCode.unknownWindow') }}</Label>
              <div class="flex items-center gap-3">
                <div class="min-w-0 flex-1">
                  <Input
                    v-if="!isEditMode && !form.unlimited_balance"
                    id="form-balance"
                    :model-value="form.initial_balance_usd ?? ''"
                    type="number"
                    step="0.01"
                    min="0.01"
                    :placeholder="t('ui.initialQuotaUsd')"
                    class="h-10"
                    @update:model-value="(v) => form.initial_balance_usd = parseNumberInput(v, { allowFloat: true, min: 0.01 })"
                  />
                  <span
                    v-else
                    class="flex h-10 w-full items-center rounded-lg border bg-background px-3 text-sm text-muted-foreground opacity-60"
                  >{{ balanceDisplayText }}</span>
                </div>
                <Switch
                  :model-value="form.unlimited_balance ?? false"
                  class="shrink-0"
                  @update:model-value="(v) => form.unlimited_balance = v"
                />
              </div>
              <p
                v-if="isEditMode"
                class="text-xs text-muted-foreground"
              >
                {{ form.unlimited_balance ? t('ui.thisKeyCurrentlyHasUnlimitedStandaloneQuota') : t('ui.thisKeyIsLimitedByItsStandaloneWalletBalanceUse') }}
              </p>
            </div>

            <div class="space-y-2">
              <Label
                for="form-expires-at"
                class="text-sm font-medium"
              >{{ t('ui.validity') }}</Label>
              <div class="flex items-center gap-2">
                <div class="relative min-w-0 flex-1">
                  <Input
                    id="form-expires-at"
                    :model-value="form.expires_at || ''"
                    type="date"
                    :min="minExpiryDate"
                    class="h-10 pr-8"
                    :placeholder="form.expires_at ? '' : t('ui.neverExpires')"
                    @update:model-value="(v) => form.expires_at = v || undefined"
                  />
                  <button
                    v-if="form.expires_at"
                    type="button"
                    class="absolute right-2 top-1/2 -translate-y-1/2 text-muted-foreground hover:text-foreground"
                    :title="t('ui.clearNeverExpires')"
                    @click="clearExpiryDate"
                  >
                    <X class="h-4 w-4" />
                  </button>
                </div>
                <label
                  class="flex h-10 items-center gap-1.5 whitespace-nowrap rounded-md border bg-muted/50 px-2 text-xs cursor-pointer"
                  :class="!form.expires_at ? 'opacity-50 cursor-not-allowed' : ''"
                >
                  <input
                    v-model="form.auto_delete_on_expiry"
                    type="checkbox"
                    class="h-3.5 w-3.5 rounded border-gray-300 cursor-pointer"
                    :disabled="!form.expires_at"
                  > {{ t('ui.deleteOnExpiration') }} </label>
              </div>
              <p class="text-xs text-muted-foreground">
                {{ form.expires_at ? t('ui.afterExpirationa8ed195') + (form.auto_delete_on_expiry ? t('ui.deleteAutomatically') : t('ui.disableOnly')) + t('ui.expiresAt2359OnThatDay') : t('ui.leaveEmptyForNoExpiration') }}
              </p>
            </div>
          </div>
        </section>

        <section>
          <div class="rounded-lg border border-border bg-muted/30 px-4 py-3">
            <div class="flex items-center justify-between gap-3">
              <Label class="text-sm font-medium">{{ t('ui.sensitiveInformationProtection') }}</Label>
              <Switch v-model="form.chat_pii_redaction_enabled" />
            </div>
            <div
              v-if="form.chat_pii_redaction_enabled"
              class="mt-3 flex items-center justify-between gap-3 border-t border-border/60 pt-3"
            >
              <Label class="text-sm font-medium">{{ t('ui.placeholderNotes') }}</Label>
              <Switch v-model="form.chat_pii_redaction_placeholder_notice" />
            </div>
          </div>
        </section>

        <Collapsible
          v-model:open="accessRestrictionsExpanded"
          class="rounded-lg border border-border"
        >
          <CollapsibleTrigger as-child>
            <button
              type="button"
              class="flex w-full items-center justify-between gap-3 px-4 py-3 text-left transition-colors hover:bg-muted/50"
            >
              <span class="text-sm font-medium">{{ t('guide.nav.strategy.rateLimit') }}</span>
              <span class="flex items-center gap-1.5 text-xs text-muted-foreground">
                {{ accessRestrictionsExpanded ? t('ui.collapse') : t('ui.expand') }}
                <ChevronDown
                  class="h-4 w-4 transition-transform"
                  :class="accessRestrictionsExpanded ? 'rotate-180' : ''"
                />
              </span>
            </button>
          </CollapsibleTrigger>

          <CollapsibleContent>
            <div class="grid gap-y-4 border-t border-border px-4 py-4">
              <!-- 提供商 -->
              <div class="space-y-2">
                <Label class="text-sm font-medium">{{ t('ui.allowedProviders') }}</Label>
                <div class="flex items-center gap-3">
                  <div class="flex-1 min-w-0">
                    <MultiSelect
                      v-model="form.allowed_providers"
                      :options="providerOptions"
                      :search-threshold="0"
                      teleport
                      :disabled="form.provider_unrestricted"
                      :placeholder="form.provider_unrestricted ? t('ui.noRestriction') : t('ui.noneSelectedAllDisabled')"
                      :empty-text="t('ui.noProvidersAvailable')"
                      :no-results-text="t('ui.noMatchingProviders')"
                      :search-placeholder="t('ui.searchProviderNames')"
                    />
                  </div>
                  <Switch
                    v-model="form.provider_unrestricted"
                    class="shrink-0"
                  />
                </div>
              </div>

              <!-- 端点 -->
              <div class="space-y-2">
                <Label class="text-sm font-medium">{{ t('ui.allowedEndpoints') }}</Label>
                <div class="flex items-center gap-3">
                  <div class="flex-1 min-w-0">
                    <MultiSelect
                      v-model="form.allowed_api_formats"
                      :options="apiFormatOptions"
                      :search-threshold="0"
                      teleport
                      :disabled="form.api_format_unrestricted"
                      :placeholder="form.api_format_unrestricted ? t('ui.noRestriction') : t('ui.noneSelectedAllDisabled')"
                      :empty-text="t('ui.noEndpointsAvailable')"
                      :no-results-text="t('ui.noMatchingEndpoints')"
                      :search-placeholder="t('ui.searchEndpoints')"
                    />
                  </div>
                  <Switch
                    v-model="form.api_format_unrestricted"
                    class="shrink-0"
                  />
                </div>
              </div>

              <!-- 模型 -->
              <div class="space-y-2">
                <Label class="text-sm font-medium">{{ t('ui.allowedModels879ffef') }}</Label>
                <div class="flex items-center gap-3">
                  <div class="flex-1 min-w-0">
                    <MultiSelect
                      v-model="form.allowed_models"
                      :options="modelOptions"
                      :search-threshold="0"
                      teleport
                      :disabled="form.model_unrestricted"
                      :placeholder="form.model_unrestricted ? t('ui.noRestriction') : t('ui.noneSelectedAllDisabled')"
                      :empty-text="t('ui.noModelsAvailable')"
                      :no-results-text="t('ui.noMatchingModels')"
                      :search-placeholder="t('ui.searchModelNames')"
                    />
                  </div>
                  <Switch
                    v-model="form.model_unrestricted"
                    class="shrink-0"
                  />
                </div>
              </div>

              <div class="space-y-2">
                <Label
                  for="form-rate-limit"
                  class="text-sm font-medium"
                >{{ t('ui.rateLimitRequestsMin') }}</Label>
                <div class="flex items-center gap-3">
                  <div class="flex-1 min-w-0">
                    <Input
                      v-if="!form.rate_limit_inherited"
                      id="form-rate-limit"
                      :model-value="form.rate_limit ?? ''"
                      type="number"
                      min="0"
                      max="10000"
                      :placeholder="t('ui.0NoRateLimit')"
                      class="h-10"
                      @update:model-value="(v) => form.rate_limit = parseNumberInput(v, { min: 0, max: 10000 })"
                    />
                    <span
                      v-else
                      class="flex h-10 w-full items-center rounded-lg border bg-background px-3 text-sm text-muted-foreground opacity-60"
                    >{{ t('theme.system') }}</span>
                  </div>
                  <Switch
                    v-model="form.rate_limit_inherited"
                    class="shrink-0"
                  />
                </div>
              </div>

              <div class="space-y-2">
                <Label
                  for="form-concurrent-limit"
                  class="text-sm font-medium"
                >{{ t('ui.concurrencyLimit') }}</Label>
                <div class="flex items-center gap-3">
                  <div class="flex-1 min-w-0">
                    <Input
                      v-if="!form.concurrent_limit_inherited"
                      id="form-concurrent-limit"
                      :model-value="form.concurrent_limit ?? ''"
                      type="number"
                      min="0"
                      max="10000"
                      :placeholder="t('ui.0Unlimited')"
                      class="h-10"
                      @update:model-value="(v) => form.concurrent_limit = parseNumberInput(v, { min: 0, max: 10000 })"
                    />
                    <span
                      v-else
                      class="flex h-10 w-full items-center rounded-lg border bg-background px-3 text-sm text-muted-foreground opacity-60"
                    >{{ t('ui.noRestriction') }}</span>
                  </div>
                  <Switch
                    v-model="form.concurrent_limit_inherited"
                    class="shrink-0"
                  />
                </div>
                <p class="text-xs text-muted-foreground">
                  {{ t('ui.leaveEmptyOrEnter0ForUnlimitedConcurrency') }}
                </p>
              </div>

              <div class="space-y-2">
                <Label
                  for="form-ip-rules"
                  class="text-sm font-medium"
                >{{ t('ui.ipRestrictions477036d') }}</Label>
                <Input
                  id="form-ip-rules"
                  v-model="form.ip_rules_text"
                  class="h-10"
                  :placeholder="t('ui.eG203011310100009507553')"
                />
                <p class="text-xs text-muted-foreground">
                  {{ t('ui.leaveEmptyForNoRestrictionSupportsIpCidrIpv4Wildcards') }}
                </p>
              </div>
            </div>
          </CollapsibleContent>
        </Collapsible>
      </div>
    </form>

    <template #footer>
      <Button
        variant="outline"
        type="button"
        class="h-10 px-5"
        @click="handleCancel"
      >
        {{ t('common.cancel') }}
      </Button>
      <Button
        :disabled="saving"
        class="h-10 px-5"
        @click="handleSubmit"
      >
        {{ saving ? (isEditMode ? t('ui.updating') : t('ui.creating')) : (isEditMode ? t('ui.update') : t('ui.create')) }}
      </Button>
    </template>
  </Dialog>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'

import { ref, computed, watch } from 'vue'
import {
  Dialog,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Button,
  Input,
  Label,
  Switch,
} from '@/components/ui'
import { ChevronDown, Plus, SquarePen, X } from 'lucide-vue-next'
import { useFormDialog } from '@/composables/useFormDialog'
import { MultiSelect } from '@/components/common'
import { getProvidersSummary } from '@/api/endpoints/providers'
import { getGlobalModels } from '@/api/globalModels'
import { adminApi } from '@/api/admin'
import { log } from '@/utils/logger'
import { parseNumberInput } from '@/utils/form'
import {
  mergeChatPiiRedactionFeatureSettings,
  readChatPiiRedactionFeatureSettings,
} from '@/utils/featureSettings'
import type { ProviderWithEndpointsSummary, GlobalModelResponse } from '@/api/endpoints/types'

export interface StandaloneKeyFormData {
  id?: string
  name: string
  initial_balance_usd?: number
  current_balance_usd?: number | null
  unlimited_balance?: boolean
  expires_at?: string  // ISO 日期字符串，如 "2025-12-31"，undefined = 永不过期
  rate_limit?: number | null
  concurrent_limit?: number | null
  auto_delete_on_expiry: boolean
  allowed_providers?: string[] | null
  allowed_api_formats?: string[] | null
  allowed_models?: string[] | null
  ip_rules?: string[] | null
  feature_settings?: Record<string, unknown> | null
}

interface StandaloneKeyFormState {
  id?: string
  name: string
  initial_balance_usd?: number
  current_balance_usd?: number | null
  unlimited_balance?: boolean
  expires_at?: string
  rate_limit_inherited: boolean
  rate_limit?: number
  concurrent_limit_inherited: boolean
  concurrent_limit?: number
  auto_delete_on_expiry: boolean
  provider_unrestricted: boolean
  api_format_unrestricted: boolean
  model_unrestricted: boolean
  allowed_providers: string[]
  allowed_api_formats: string[]
  allowed_models: string[]
  ip_rules_text: string
  chat_pii_redaction_enabled: boolean
  chat_pii_redaction_placeholder_notice: boolean
}

const props = defineProps<{
  open: boolean
  apiKey: StandaloneKeyFormData | null
}>()

const emit = defineEmits<{
  close: []
  submit: [data: StandaloneKeyFormData]
}>()

const { t } = useI18n()

const isOpen = computed(() => props.open)
const saving = ref(false)
const accessRestrictionsExpanded = ref(false)

// 选项数据
const providers = ref<ProviderWithEndpointsSummary[]>([])
const globalModels = ref<GlobalModelResponse[]>([])
const allApiFormats = ref<string[]>([])

const providerOptions = computed(() =>
  providers.value.map((provider) => ({
    value: provider.id,
    label: provider.name,
  }))
)
const apiFormatOptions = computed(() =>
  allApiFormats.value.map((format) => ({
    value: format,
    label: format,
  }))
)
const modelOptions = computed(() =>
  globalModels.value.map((model) => ({
    value: model.name,
    label: model.name,
  }))
)

// 表单数据
const form = ref<StandaloneKeyFormState>({
  name: '',
  initial_balance_usd: 10,
  current_balance_usd: undefined,
  unlimited_balance: false,
  expires_at: undefined,
  rate_limit_inherited: true,
  rate_limit: undefined,
  concurrent_limit_inherited: true,
  concurrent_limit: undefined,
  auto_delete_on_expiry: false,
  provider_unrestricted: true,
  api_format_unrestricted: true,
  model_unrestricted: true,
  allowed_providers: [],
  allowed_api_formats: [],
  allowed_models: [],
  ip_rules_text: '',
  chat_pii_redaction_enabled: false,
  chat_pii_redaction_placeholder_notice: true,
})

function formatDateInputValue(date: Date): string {
  const year = date.getFullYear()
  const month = `${date.getMonth() + 1}`.padStart(2, '0')
  const day = `${date.getDate()}`.padStart(2, '0')
  return `${year}-${month}-${day}`
}

// 计算最小可选日期（明天）
const minExpiryDate = computed(() => {
  const tomorrow = new Date()
  tomorrow.setHours(0, 0, 0, 0)
  tomorrow.setDate(tomorrow.getDate() + 1)
  return formatDateInputValue(tomorrow)
})

const balanceDisplayText = computed(() => {
  if (form.value.unlimited_balance) {
    return t('ui.unlimitedStandaloneQuota')
  }
  if (isEditMode.value) {
    const currentBalance = form.value.current_balance_usd ?? form.value.initial_balance_usd ?? 0
    return `当前独立钱包余额 $${currentBalance.toFixed(2)}`
  }
  return t('ui.limitedByStandaloneWalletBalance')
})

function resetForm() {
  form.value = {
    name: '',
    initial_balance_usd: 10,
    current_balance_usd: undefined,
    unlimited_balance: false,
    expires_at: undefined,
    rate_limit_inherited: true,
    rate_limit: undefined,
    concurrent_limit_inherited: true,
    concurrent_limit: undefined,
    auto_delete_on_expiry: false,
    provider_unrestricted: true,
    api_format_unrestricted: true,
    model_unrestricted: true,
    allowed_providers: [],
    allowed_api_formats: [],
    allowed_models: [],
    ip_rules_text: '',
    chat_pii_redaction_enabled: false,
    chat_pii_redaction_placeholder_notice: true,
  } as typeof form.value
}

function loadKeyData() {
  if (!props.apiKey) return
  const redactionFeature = readChatPiiRedactionFeatureSettings(props.apiKey.feature_settings)
  form.value = {
    id: props.apiKey.id,
    name: props.apiKey.name || '',
    initial_balance_usd: props.apiKey.initial_balance_usd,
    current_balance_usd: props.apiKey.current_balance_usd ?? props.apiKey.initial_balance_usd ?? null,
    unlimited_balance: props.apiKey.initial_balance_usd == null,
    expires_at: props.apiKey.expires_at,
    rate_limit_inherited: props.apiKey.rate_limit == null,
    rate_limit: props.apiKey.rate_limit ?? undefined,
    concurrent_limit_inherited: props.apiKey.concurrent_limit == null,
    concurrent_limit: props.apiKey.concurrent_limit ?? undefined,
    auto_delete_on_expiry: props.apiKey.auto_delete_on_expiry,
    provider_unrestricted: props.apiKey.allowed_providers == null,
    api_format_unrestricted: props.apiKey.allowed_api_formats == null,
    model_unrestricted: props.apiKey.allowed_models == null,
    allowed_providers: props.apiKey.allowed_providers ? [...props.apiKey.allowed_providers] : [],
    allowed_api_formats: props.apiKey.allowed_api_formats ? [...props.apiKey.allowed_api_formats] : [],
    allowed_models: props.apiKey.allowed_models ? [...props.apiKey.allowed_models] : [],
    ip_rules_text: props.apiKey.ip_rules?.join(', ') ?? '',
    chat_pii_redaction_enabled: redactionFeature.enabled,
    chat_pii_redaction_placeholder_notice: redactionFeature.inject_model_instruction,
  } as typeof form.value
}

const { isEditMode, handleDialogUpdate, handleCancel } = useFormDialog({
  isOpen: () => props.open,
  entity: () => props.apiKey,
  isLoading: saving,
  onClose: () => emit('close'),
  loadData: loadKeyData,
  resetForm,
})

// 加载选项数据
async function loadAccessRestrictionOptions() {
  try {
    const [providersResponse, modelsData, formatsData] = await Promise.all([
      getProvidersSummary({ page_size: 9999 }),
      getGlobalModels({ limit: 1000, is_active: true }),
      adminApi.getApiFormats()
    ])
    providers.value = providersResponse.items
    globalModels.value = modelsData.models || []
    allApiFormats.value = formatsData.formats?.map((f: { value: string }) => f.value) || []
  } catch (err) {
    log.error('加载访问限制选项失败:', err)
  }
}

// 清空过期日期（同时清空到期删除选项）
function clearExpiryDate() {
  form.value.expires_at = undefined
  form.value.auto_delete_on_expiry = false
}

// 提交表单
function handleSubmit() {
  emit('submit', {
    id: form.value.id,
    name: form.value.name,
    initial_balance_usd: form.value.initial_balance_usd,
    unlimited_balance: form.value.unlimited_balance,
    expires_at: form.value.expires_at,
    rate_limit: form.value.rate_limit_inherited ? null : (form.value.rate_limit ?? 0),
    concurrent_limit: form.value.concurrent_limit_inherited ? null : (form.value.concurrent_limit ?? 0),
    auto_delete_on_expiry: form.value.auto_delete_on_expiry,
    allowed_providers: form.value.provider_unrestricted ? null : [...form.value.allowed_providers],
    allowed_api_formats: form.value.api_format_unrestricted ? null : [...form.value.allowed_api_formats],
    allowed_models: form.value.model_unrestricted ? null : [...form.value.allowed_models],
    ip_rules: parseIpRulesInput(form.value.ip_rules_text),
    feature_settings: mergeChatPiiRedactionFeatureSettings(props.apiKey?.feature_settings, {
      enabled: form.value.chat_pii_redaction_enabled,
      inject_model_instruction: form.value.chat_pii_redaction_placeholder_notice,
    }),
  })
}

function parseIpRulesInput(value: string): string[] | null {
  const items = value
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean)
  return items.length > 0 ? items : null
}

// 设置保存状态
function setSaving(value: boolean) {
  saving.value = value
}

// 监听打开状态，加载选项数据
watch(isOpen, (val) => {
  if (val) {
    accessRestrictionsExpanded.value = false
    loadAccessRestrictionOptions()
  }
})

watch(
  () => form.value.unlimited_balance,
  (unlimited) => {
    if (unlimited) {
      form.value.initial_balance_usd = undefined
    } else if (form.value.initial_balance_usd == null) {
      form.value.initial_balance_usd = 10
    }
  }
)

watch(
  () => form.value.concurrent_limit_inherited,
  (inherited) => {
    if (!inherited && form.value.concurrent_limit == null) {
      form.value.concurrent_limit = 0
    }
  }
)

defineExpose({
  setSaving
})

</script>

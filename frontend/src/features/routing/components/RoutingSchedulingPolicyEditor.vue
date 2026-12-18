<template>
  <section
    :class="[
      layout === 'config-only' ? 'config-only-editor' : 'space-y-4',
      { 'policy-dialog': dialog, 'space-y-2': layout === 'config-only' && !dialog },
      { 'config-only-editor--sidebar': layout === 'config-only' && sidebar },
    ]"
  >
    <div
      v-if="layout !== 'config-only'"
      class="flex flex-wrap items-start justify-between gap-3"
    >
      <div>
        <h3 class="text-sm font-medium">
          {{ t('ui.routingConfiguration') }}
        </h3>
      </div>
      <Button
        v-if="scopeMode === 'selected'"
        type="button"
        variant="outline"
        size="sm"
        class="shrink-0 gap-1.5"
        :disabled="!canAddEntry"
        :title="addEntryHint"
        :aria-label="t('ui.addSchedulingConfiguration')"
        @click="addEntry"
      >
        <Plus class="h-3.5 w-3.5" /> {{ t('ui.addConfiguration') }}
      </Button>
    </div>

    <div
      v-if="layout === 'config-only'"
      class="scheduling-toolbar"
      :class="{
        'scheduling-toolbar--composed': !sidebar && ($slots['toolbar-leading'] || $slots['toolbar-actions']),
        'scheduling-toolbar--sidebar': sidebar,
      }"
    >
      <div
        v-if="$slots['toolbar-leading']"
        class="scheduling-toolbar__leading min-w-0"
      >
        <slot name="toolbar-leading" />
      </div>
      <div class="scheduling-toolbar__scope min-w-0 space-y-1.5">
        <div
          v-if="dialog"
          class="flex items-center gap-1 text-sm font-medium"
        >
          {{ t('nav.routing') }}
          <HelpHint
            :label="t('nav.routing')"
            :text="schedulingDescription"
            portal
          />
        </div>
        <span
          v-else
          class="flex h-6 items-center text-xs font-medium text-muted-foreground"
        >{{ t('ui.modelConfiguration') }}</span>
        <div
          role="group"
          :aria-label="t('ui.schedulingScope')"
          class="scheduling-switch w-full grid-cols-2"
        >
          <button
            v-for="mode in scopeModes"
            :key="mode.value"
            type="button"
            class="scheduling-switch__option"
            :aria-label="mode.label"
            :aria-pressed="scopeMode === mode.value"
            :disabled="disabled"
            @click="chooseScope(mode.value)"
          >
            {{ !dialog && mode.value === 'all' ? t('ui.globalConfiguration') : mode.label }}
          </button>
        </div>
      </div>
      <div
        v-if="!sidebar && $slots['toolbar-actions']"
        class="scheduling-toolbar__actions min-w-0"
      >
        <slot name="toolbar-actions" />
      </div>
    </div>
    <div
      v-else
      role="group"
      :aria-label="t('ui.schedulingScope')"
      class="scheduling-switch w-full grid-cols-2"
    >
      <button
        v-for="mode in scopeModes"
        :key="mode.value"
        type="button"
        class="scheduling-switch__option"
        :aria-label="mode.label"
        :aria-pressed="scopeMode === mode.value"
        :disabled="disabled"
        @click="setScopeMode(mode.value)"
      >
        {{ mode.label }}
      </button>
    </div>

    <div
      v-if="dialog && modelNotice"
      role="status"
      class="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg bg-muted px-3 py-2 text-xs"
    >
      <span class="min-w-0 flex-1">
        {{ modelNotice }}
      </span>
      <a
        v-if="!loadingModels && !modelsError"
        :href="modelManagementUrl"
        target="_blank"
        rel="noopener"
        class="inline-flex items-center gap-1 font-medium hover:underline"
      >
        {{ t('nav.modelManagement') }}
        <ExternalLink class="size-3" />
      </a>
      <Button
        v-if="!loadingModels"
        variant="ghost"
        size="sm"
        class="h-7 gap-1 px-1.5 text-xs"
        :disabled="disabled"
        :aria-label="t('ui.refresh')"
        @click="emit('reload-models')"
      >
        <RefreshCw class="size-3" />{{ t('ui.refresh') }}
      </Button>
    </div>
    <p
      v-if="dialog && scopeMode === 'all' && initiallyScoped && selectedModelsDraft"
      class="mt-2 flex items-start gap-1.5 text-xs leading-5 text-muted-foreground"
      role="status"
    >
      <Info class="mt-0.5 size-4 shrink-0 text-primary" />
      {{ t('ui.removeModelRulesOnSave') }}
    </p>
    <div
      v-if="layout === 'config-only' && scopeMode === 'all' && selectedEntry"
      :class="dialog ? 'mt-3' : 'min-w-0 space-y-1.5 border-t border-border/50 pt-2'"
    >
      <div
        v-if="!dialog"
        class="flex h-6 items-center gap-1 text-xs font-medium text-muted-foreground"
      >
        <span>{{ t('nav.routing') }}</span>
        <HelpHint
          :label="t('nav.routing')"
          :text="schedulingDescription"
          :portal="sidebar"
        />
      </div>
      <div
        role="group"
        :aria-label="t('nav.routing')"
        :class="dialog ? 'strategy-list' : 'scheduling-switch w-full grid-cols-3'"
      >
        <button
          v-for="mode in schedulingModes"
          :key="mode.value"
          type="button"
          :class="dialog ? 'strategy-choice' : 'scheduling-switch__option'"
          :aria-label="mode.label"
          :aria-description="dialog ? mode.description : undefined"
          :aria-pressed="selectedEntry.schedulingMode === mode.value"
          :disabled="disabled"
          @click="updateEntry(selectedEntry.id, { schedulingMode: mode.value })"
        >
          <template v-if="dialog">
            <component
              :is="mode.icon"
              class="size-[18px] shrink-0"
            />
            <span class="text-sm font-medium">{{ mode.label }}</span>
            <span class="strategy-description text-xs leading-5 text-muted-foreground">{{ mode.description }}</span>
            <Check
              v-if="selectedEntry.schedulingMode === mode.value"
              aria-hidden="true"
              class="choice-indicator size-4"
              :stroke-width="2.5"
            />
          </template>
          <template v-else>
            {{ mode.label }}
          </template>
        </button>
      </div>
    </div>

    <fieldset
      v-if="layout === 'config-only' && scopeMode === 'selected'"
      :disabled="disabled"
      :inert="disabled"
      class="min-w-0 space-y-2 border-t border-border/50 pt-2"
      :class="{ 'mt-3': dialog }"
    >
      <div
        v-if="dialog"
        class="flex flex-wrap items-center justify-between gap-2 pt-1"
      >
        <span class="text-xs leading-5 text-muted-foreground">
          {{ t('ui.otherModelStrategy', { mode: schedulingModeLabel(defaultMode) }) }}
        </span>
        <Button
          variant="ghost"
          size="sm"
          class="h-8 gap-1 px-2 text-xs"
          :disabled="!canAddEntry"
          :title="addEntryHint"
          :aria-label="t('ui.addSchedulingConfiguration')"
          @click="addEntry"
        >
          <Plus class="size-4" />{{ t('ui.addRule') }}
        </Button>
      </div>
      <div
        ref="ruleList"
        role="group"
        :aria-label="t('ui.modelSchedulingConfiguration')"
        :class="dialog ? 'space-y-2' : 'divide-y divide-border/60 border-b border-border/60'"
      >
        <section
          v-for="(entry, index) in entries"
          :key="entry.id"
          class="min-w-0"
          :class="{ 'model-rule': dialog, 'model-rule--selected': dialog && selectedEntryId === entry.id }"
          :aria-label="t('ui.schedulingConfigurationValue', { value: index + 1 })"
        >
          <div class="flex min-w-0 items-center">
            <button
              type="button"
              class="flex min-h-10 min-w-0 flex-1 items-center gap-2 rounded-md px-1 text-left text-xs hover:bg-muted/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring disabled:opacity-50"
              :class="selectedEntryId === entry.id && !dialog ? 'text-primary' : 'text-foreground'"
              :aria-label="t('ui.selectSchedulingConfigurationValue', { value: index + 1 })"
              :aria-pressed="selectedEntryId === entry.id"
              :aria-expanded="dialog ? undefined : expandedId === entry.id"
              :title="dialog ? t('ui.selectRuleForPriority') : undefined"
              :disabled="disabled"
              @click="dialog ? selectEntry(entry.id) : toggleEntry(entry.id)"
            >
              <span
                v-if="dialog"
                class="rule-number"
              >{{ index + 1 }}</span>
              <ChevronRight
                v-else
                class="h-3.5 w-3.5 shrink-0 transition-transform"
                :class="expandedId === entry.id ? 'rotate-90' : ''"
              />
              <span
                class="min-w-0 flex-1 truncate font-medium"
                :title="entry.scope === 'selected' ? entry.models.join('、') : t('ui.defaultConfiguration')"
              >{{ scopeSummary(entry) }}</span>
              <span
                v-if="!dialog"
                class="shrink-0 text-muted-foreground"
              >{{ schedulingModeLabel(entry.schedulingMode) }}</span>
            </button>
            <RoutingModelSelectionPopover
              v-if="entry.scope === 'selected'"
              :show-label="dialog"
              :open="editingModelsId === entry.id"
              :model-value="entry.models"
              :models="globalModels"
              :assigned-models="otherModelOwners(entry.id)"
              :loading="loadingModels"
              :error="modelsError"
              :disabled="disabled"
              @update:open="open => setModelEditorOpen(entry.id, open)"
              @update:model-value="models => updateEntry(entry.id, { models })"
              @reload="emit('reload-models')"
            />
            <Button
              v-if="entries.length > 1"
              type="button"
              variant="ghost"
              size="icon"
              class="mr-0.5 h-7 w-7 shrink-0 text-muted-foreground hover:text-destructive"
              :aria-label="t('ui.deleteSchedulingConfigurationValue', { value: index + 1 })"
              :disabled="disabled"
              @click="removeEntry(entry.id)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
          <div
            v-if="!dialog && selectedEntryId === entry.id && expandedId === entry.id"
            role="region"
            :aria-label="t('ui.applicableModelsForThisConfiguration')"
            class="min-w-0 px-1 pb-2"
          >
            <span
              v-if="entry.scope === 'selected'"
              class="mb-1.5 block text-xs font-medium text-muted-foreground"
            >{{ t('ui.applicableModels') }}</span>
            <div
              v-if="entry.models.length"
              class="flex min-w-0 flex-wrap gap-1.5 py-1"
              :aria-label="t('ui.configuredModels')"
            >
              <span
                v-for="name in entry.models"
                :key="name"
                class="max-w-full break-words rounded-md bg-muted/70 px-2 py-1 text-xs text-foreground [overflow-wrap:anywhere]"
                :title="name"
              >{{ modelDisplayName(name) }}</span>
            </div>
            <p
              v-else-if="entry.scope === 'selected'"
              class="py-2 text-xs leading-5 text-muted-foreground"
            >
              {{ t('ui.selectApplicableModels1fcd022') }}
            </p>
            <p
              v-else
              class="py-2 text-xs leading-5 text-muted-foreground"
            >
              {{ t('ui.thisDefaultConfigurationAppliesToModelsWithoutASeparateConfiguration') }}
            </p>
          </div>
          <div
            v-if="dialog || (selectedEntryId === entry.id && expandedId === entry.id)"
            :class="dialog ? 'min-w-0' : 'min-w-0 space-y-1.5 px-1 pb-3 pt-1'"
          >
            <div
              v-if="!dialog"
              class="flex h-6 items-center gap-1 text-xs font-medium text-muted-foreground"
            >
              <span>{{ t('nav.routing') }}</span>
              <HelpHint
                :label="t('nav.routing')"
                :text="schedulingDescription"
                :portal="sidebar"
              />
            </div>
            <div
              role="group"
              :aria-label="t('nav.routing')"
              class="scheduling-switch w-full grid-cols-3"
            >
              <button
                v-for="mode in schedulingModes"
                :key="mode.value"
                type="button"
                class="scheduling-switch__option"
                :aria-label="mode.label"
                :aria-description="mode.description"
                :title="mode.description"
                :aria-pressed="entry.schedulingMode === mode.value"
                :disabled="disabled"
                @click="updateEntry(entry.id, { schedulingMode: mode.value })"
              >
                {{ mode.label }}
              </button>
            </div>
          </div>
        </section>
      </div>
      <Button
        v-if="!dialog"
        type="button"
        variant="ghost"
        size="sm"
        class="h-8 w-full gap-1 px-2 text-xs"
        :disabled="!canAddEntry"
        :title="addEntryHint"
        :aria-label="t('ui.addSchedulingConfiguration')"
        @click="addEntry"
      >
        <Plus class="h-3.5 w-3.5" /> {{ t('ui.addConfiguration') }}
      </Button>
    </fieldset>
    <fieldset
      v-if="layout !== 'config-only'"
      :disabled="disabled"
      :inert="disabled"
      class="min-w-0 space-y-3"
    >
      <section
        v-for="(entry, index) in entries"
        :key="entry.id"
        :class="scopeMode === 'selected' ? 'rounded-lg border border-border/60' : ''"
        :aria-label="t('ui.schedulingConfigurationValue', { value: index + 1 })"
      >
        <div
          v-if="scopeMode === 'selected'"
          class="flex items-center gap-3 px-4 py-3"
        >
          <button
            type="button"
            class="flex min-w-0 flex-1 items-center gap-3 text-left"
            :aria-label="expandedId === entry.id ? t('routing.collapseConfiguration', { index: index + 1 }) : t('routing.expandConfiguration', { index: index + 1 })"
            :aria-expanded="expandedId === entry.id"
            @click="toggleEntry(entry.id)"
          >
            <ChevronRight
              class="h-4 w-4 shrink-0 text-muted-foreground transition-transform"
              :class="expandedId === entry.id ? 'rotate-90' : ''"
            />
            <span class="min-w-0">
              <span
                class="block truncate text-sm font-medium"
                :title="entry.scope === 'selected' ? entry.models.join('、') : t('ui.defaultConfiguration')"
              >
                {{ scopeSummary(entry) }}
              </span>
              <span class="mt-0.5 block text-xs text-muted-foreground"> {{ t('common.configure') }} {{ index + 1 }} · {{ schedulingModeLabel(entry.schedulingMode) }}
              </span>
            </span>
          </button>
          <Button
            v-if="entries.length > 1"
            type="button"
            variant="ghost"
            size="icon"
            class="h-8 w-8 shrink-0 text-muted-foreground hover:text-destructive"
            :aria-label="t('ui.deleteSchedulingConfigurationValue', { value: index + 1 })"
            @click="removeEntry(entry.id)"
          >
            <Trash2 class="h-4 w-4" />
          </Button>
        </div>

        <div
          v-if="scopeMode === 'all' || expandedId === entry.id"
          class="space-y-5"
          :class="scopeMode === 'selected' ? 'border-t border-border/60 p-4' : ''"
        >
          <div
            v-if="entry.scope === 'selected'"
            class="min-w-0"
          >
            <div class="min-w-0 space-y-2">
              <h4 class="text-sm font-medium">
                {{ t('ui.applicableModels') }}
              </h4>
              <RoutingModelSelector
                :model-value="entry.models"
                :models="globalModels"
                :assigned-models="otherModelOwners(entry.id)"
                :loading="loadingModels"
                :error="modelsError"
                :disabled="disabled"
                @update:model-value="models => updateEntry(entry.id, { models })"
                @reload="emit('reload-models')"
              />
            </div>
          </div>

          <div
            v-if="entry.scope === 'all' || entry.models.length > 0"
            class="space-y-4"
            :class="entry.scope === 'selected' ? 'border-t border-border/60 pt-4' : ''"
          >
            <h4 class="text-sm font-medium">
              {{ t('ui.schedulingSettings') }}
            </h4>
            <div class="rounded-md bg-primary/5 px-3 py-2 text-xs leading-relaxed text-muted-foreground">
              <template v-if="entry.scope === 'all'">
                {{ scopeMode === 'all' ? t('ui.thisConfigurationAppliesToAllModelsIncludingNewModelsAutomatically') : t('ui.thisDefaultConfigurationAppliesToModelsWithoutASeparateConfigurationb0e4eaf') }}
              </template>
              <template v-else>
                {{ t('ui.editingTheConfigurationSharedBy') }} {{ entry.models.length }} {{ t('ui.models4e3a7e6') }} <span class="text-foreground">{{ entry.models.join('、') }}</span>{{ t('ui.changesToTheSchedulingMethodOrOrderHereApplyTo') }}
              </template>
            </div>
            <div class="max-w-xl">
              <div class="space-y-1.5 text-sm">
                <span class="text-muted-foreground">{{ t('nav.routing') }}</span>
                <div
                  role="group"
                  :aria-label="t('nav.routing')"
                  class="scheduling-switch grid-cols-3"
                >
                  <button
                    v-for="mode in schedulingModes"
                    :key="mode.value"
                    type="button"
                    class="scheduling-switch__option"
                    :aria-pressed="entry.schedulingMode === mode.value"
                    :disabled="disabled"
                    @click="updateEntry(entry.id, { schedulingMode: mode.value })"
                  >
                    {{ mode.label }}
                  </button>
                </div>
              </div>
            </div>
            <RoutingPriorityPolicyEditor
              :config="schedulingPolicyEditorConfig(config, entry)"
              :provider-model-ids="entry.scope === 'selected' ? providerModelIds(entry) : undefined"
              :show-scheduling-mode="false"
              :refresh-revision="refreshRevision"
              :subtitle="entry.scope === 'all' ? t('ui.modelsWithinThisConfigurationShareTheSameOrderWhichApplies') : t('ui.valueModelsShareThisOrderWhichAppliesOnlyToCandidates', { count: entry.models.length })"
              @update:config="value => updateEntry(entry.id, { policy: getDefaultModelPolicy(value) })"
              @inspect-provider="providerId => emit('inspect-provider', providerId)"
            >
              <template #provider-status="{ provider }">
                <slot
                  name="provider-status"
                  :provider="provider"
                />
              </template>
            </RoutingPriorityPolicyEditor>
          </div>
          <p
            v-else
            class="border-t border-border/60 pt-4 text-xs text-muted-foreground"
          >
            {{ t('ui.selectModelsToConfigureTheSchedulingMethodAndOrder') }}
          </p>
        </div>
      </section>
    </fieldset>
    <p
      v-if="validationError && entries.every(entry => entry.scope === 'all' || entry.models.length > 0)"
      role="alert"
      class="text-xs text-destructive"
    >
      {{ validationError }}
    </p>
    <p
      v-if="layout !== 'config-only' && scopeMode === 'selected' && !hasAllModels"
      class="text-xs text-muted-foreground"
    >
      {{ availableModels.length ? t('ui.valueMoreModelsCanBeConfigured', { count: availableModels.length }) : '' }}{{ t('ui.modelsWithoutASeparateConfigurationContinueToUseDefaultScheduling') }}
    </p>
    <div
      v-if="layout === 'config-only' && sidebar && $slots['toolbar-actions']"
      class="min-w-0 border-t border-border/50 pt-3"
    >
      <slot name="toolbar-actions" />
    </div>
  </section>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'
const props = defineProps<{
  config: RoutingGroupConfig
  refreshRevision?: number
  globalModels: GlobalModelResponse[]
  loadingModels?: boolean
  modelsError?: string | null
  disabled?: boolean
  layout?: 'embedded' | 'config-only'
  sidebar?: boolean
  dialog?: boolean
  hidden?: boolean
  initialSelection?: {
    id?: string | null
    scope: SchedulingPolicy['scope']
    modelNames: string[]
  }
}>()

const emit = defineEmits<{
  'update:config': [value: RoutingGroupConfig]
  'validity-change': [valid: boolean]
  'reload-models': []
  'inspect-provider': [providerId: string]
  'selection-change': [value: {
    id: string | null
    policy: RoutingModelPolicy | null
    priorityMode: RoutingPriorityMode
    schedulingMode: RoutingSchedulingMode
    scope: SchedulingPolicy['scope']
    modelNames: string[]
  }]
}>()

const { t, locale } = useI18n()

import { computed, nextTick, ref, watch } from 'vue'
import { Check, ChevronRight, DatabaseZap, ExternalLink, Info, ListOrdered, Plus, RefreshCw, Split, Trash2 } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import HelpHint from '@/components/common/HelpHint.vue'
import type { GlobalModelResponse } from '@/api/globalModels'
import RoutingPriorityPolicyEditor from './RoutingPriorityPolicyEditor.vue'
import RoutingModelSelector from './RoutingModelSelector.vue'
import RoutingModelSelectionPopover from './RoutingModelSelectionPopover.vue'
import type {
  RoutingGroupConfig,
  RoutingModelPolicy,
  RoutingPriorityMode,
  RoutingSchedulingMode,
} from '@/types/routing'
import { getDefaultModelPolicy, normalizeRoutingGroupConfig } from '../utils/routingPolicy'
import {
  createSchedulingPolicy,
  readSchedulingPolicies,
  schedulingPolicyEditorConfig,
  validateSchedulingPolicies,
  writeSchedulingPolicies,
  type SchedulingPolicy,
} from '../utils/schedulingPolicies'

const scopeModes = [
  { value: 'all' as const, get label() { return t('ui.allModels') } },
  { value: 'selected' as const, get label() { return t('ui.perModelRouting') } },
]
const schedulingModes = [
  {
    value: 'cache_affinity', icon: DatabaseZap,
    get label() { return t('ui.cacheAffinity951ca1e') },
    get description() { return t('ui.cacheAffinitySummary') },
  },
  {
    value: 'load_balance', icon: Split,
    get label() { return t('ui.loadBalancing9550295') },
    get description() { return t('ui.loadBalancingSummary') },
  },
  {
    value: 'fixed_order', icon: ListOrdered,
    get label() { return t('ui.fixedOrder2d32d74') },
    get description() { return t('ui.fixedOrderSummary') },
  },
] as const
const entries = ref(readSchedulingPolicies(props.config))
const initialSelection = props.initialSelection
const initialSelectedEntry = entries.value.find(entry => entry.id === initialSelection?.id)
  ?? entries.value.find(entry => initialSelection
    && entry.scope === initialSelection.scope
    && entry.models.length === initialSelection.modelNames.length
    && entry.models.every(model => initialSelection.modelNames.includes(model)))
  ?? entries.value[0]
const config = computed(() => normalizeRoutingGroupConfig(props.config))
const layout = computed(() => props.layout ?? 'embedded')
const selectedEntryId = ref<string | null>(initialSelectedEntry?.id ?? null)
const initiallyScoped = entries.value.some(entry => entry.scope === 'selected')
const scopeMode = ref<SchedulingPolicy['scope']>(initiallyScoped ? 'selected' : 'all')
const ruleList = ref<HTMLElement | null>(null)
const modelManagementUrl = `${import.meta.env.BASE_URL}admin/models`
const requestedModels = ref(false)
const modelNotice = computed(() => {
  if (!requestedModels.value && scopeMode.value !== 'selected') return ''
  if (props.loadingModels) return t('ui.loadingGlobalModels')
  if (props.modelsError) return props.modelsError
  if (!props.globalModels.length) return t('ui.noActiveSchedulingModels')
  return ''
})
let allModelsDraft: SchedulingPolicy[] | null = null
let selectedModelsDraft: SchedulingPolicy[] | null = null
let lastRuleId: string | null = null
let newRule: { id: string; previousId: string | null; config: RoutingGroupConfig } | null = null
const fallbackScheduling = {
  priority_mode: 'provider' as const,
  scheduling_mode: props.config.default_policy.scheduling_mode,
}
const defaultMode = computed(() => entries.value.find(entry => entry.scope === 'all')?.schedulingMode
  ?? fallbackScheduling.scheduling_mode)
const expandedId = ref<string | null>(initialSelectedEntry?.id ?? null)
const editingModelsId = ref<string | null>(null)
const validationError = computed(() => validateSchedulingPolicies(entries.value))
const hasAllModels = computed(() => entries.value.some(entry => entry.scope === 'all'))
const assignedModels = computed(() => new Set(entries.value.filter(entry => entry.scope === 'selected').flatMap(entry => entry.models)))
const availableModels = computed(() => props.globalModels.filter(model => !assignedModels.value.has(model.name)))
const canAddEntry = computed(() => scopeMode.value === 'selected' && !props.disabled && !props.loadingModels && !props.modelsError
  && !validationError.value && availableModels.value.length > 0)
const addEntryHint = computed(() => {
  if (validationError.value) return validationError.value
  if (props.loadingModels) return t('ui.loadingGlobalModels')
  if (props.modelsError) return t('routing.reloadModelsFirst')
  return availableModels.value.length ? t('routing.addOtherModelConfiguration') : t('routing.allModelsConfigured')
})

const selectedEntry = computed(() => entries.value.find(entry => entry.id === selectedEntryId.value) ?? entries.value[0] ?? null)
const schedulingDescription = computed(() => {
  if (selectedEntry.value?.schedulingMode === 'fixed_order') return t('routing.fixedOrderDescription')
  if (selectedEntry.value?.schedulingMode === 'load_balance') return t('routing.loadBalanceDescription')
  return t('routing.cacheAffinityDescription')
})

function emitSelection(): void {
  const entry = selectedEntry.value
  emit('selection-change', entry
    ? {
        id: entry.id,
        policy: entry.scope === 'selected' && !entry.models.length
          ? null
          : getDefaultModelPolicy({ ...config.value, model_policies: [entry.policy] }),
        priorityMode: 'provider',
        schedulingMode: entry.schedulingMode,
        scope: entry.scope,
        modelNames: [...entry.models],
      }
    : {
        id: null,
        policy: null,
        priorityMode: 'provider',
        schedulingMode: config.value.default_policy.scheduling_mode,
        scope: scopeMode.value,
        modelNames: [],
      })
}

function toggleEntry(id: string): void {
  if (props.disabled) return
  editingModelsId.value = null
  if (layout.value === 'config-only') {
    if (selectedEntryId.value === id) expandedId.value = expandedId.value === id ? null : id
    else selectEntry(id)
    return
  }
  if (expandedId.value === id) expandedId.value = null
  else {
    expandedId.value = id
  }
}

function selectEntry(id: string): void {
  if (props.disabled) return
  editingModelsId.value = null
  selectedEntryId.value = id
  expandedId.value = id
  emitSelection()
}

function setModelEditorOpen(id: string, open: boolean): void {
  if (!open) {
    if (editingModelsId.value !== id) return
    editingModelsId.value = null
    if (newRule?.id === id) {
      const previous = newRule
      newRule = null
      if (!entries.value.find(entry => entry.id === id)?.models.length) {
        // Dismissing an empty new rule restores the exact draft and directory target.
        if (entries.value.length === 1 && allModelsDraft) {
          entries.value = allModelsDraft
          scopeMode.value = 'all'
          selectedModelsDraft = null
        } else {
          entries.value = entries.value.filter(entry => entry.id !== id)
        }
        selectedEntryId.value = previous.previousId
        expandedId.value = previous.previousId
        emit('update:config', previous.config)
      }
    }
    return
  }
  if (props.disabled) return
  selectEntry(id)
  editingModelsId.value = id
}

function updateSelectedPolicy(policy: RoutingModelPolicy): void {
  const entry = selectedEntry.value
  if (!entry || props.disabled || entry.scope === 'selected' && !entry.models.length) return
  updateEntry(entry.id, { policy: { ...policy, model: '*' } })
}

defineExpose({ updateSelectedPolicy, selectEntry })

watch(validationError, error => emit('validity-change', !error), { immediate: true })
watch([selectedEntry, entries, scopeMode], emitSelection, { immediate: true, deep: true })
watch(() => props.hidden, hidden => {
  if (!hidden) return
  requestedModels.value = false
  if (editingModelsId.value) setModelEditorOpen(editingModelsId.value, false)
})

function schedulingModeLabel(mode: RoutingSchedulingMode): string {
  return schedulingModes.find(item => item.value === mode)?.label ?? mode
}

function scopeSummary(entry: SchedulingPolicy): string {
  if (entry.scope === 'all') return t('ui.defaultConfiguration')
  if (entry.models.length === 0) return t('ui.selectApplicableModels1fcd022')
  if (layout.value === 'config-only') {
    const first = entry.models[0] ?? ''
    const label = props.globalModels.find(model => model.name === first)?.display_name || first
    return label + (entry.models.length > 1 ? ` +${entry.models.length - 1}` : '')
  }
  const labels = entry.models.slice(0, 2).map(name => props.globalModels.find(model => model.name === name)?.display_name || name)
  const models = labels.join(locale.value === 'en-US' ? ', ' : '、')
  return entry.models.length > 2 ? t('routing.modelsSummary', { models, count: entry.models.length }) : models
}

function modelDisplayName(name: string): string {
  return props.globalModels.find(model => model.name === name)?.display_name || name
}

function otherModelOwners(entryId: string): Record<string, number> {
  return Object.fromEntries(entries.value.flatMap((entry, index) => entry.id !== entryId && entry.scope === 'selected'
    ? entry.models.map(model => [model, index + 1])
    : []))
}

function providerModelIds(entry: SchedulingPolicy): string[] {
  const names = new Set(entry.models)
  return props.globalModels.filter(model => names.has(model.name)).map(model => model.id)
}

function publish(): void {
  emit('update:config', writeSchedulingPolicies({
    ...props.config,
    default_policy: { ...props.config.default_policy, ...fallbackScheduling },
  }, entries.value))
}

function openRulePicker(id: string, previousId: string | null): void {
  newRule = { id, previousId, config: props.config }
  editingModelsId.value = id
  void nextTick(() => {
    ruleList.value?.querySelector('.model-rule--selected')?.scrollIntoView?.({ block: 'nearest' })
  })
}

function chooseScope(scope: SchedulingPolicy['scope']): void {
  if (props.disabled) return
  requestedModels.value = Boolean(props.dialog && scope === 'selected')
  // An empty catalog must not turn a valid global draft into an invalid model rule.
  if (requestedModels.value && modelNotice.value && !selectedModelsDraft) return
  const firstRule = props.dialog && scopeMode.value === 'all' && scope === 'selected' && !selectedModelsDraft
  const previousId = selectedEntryId.value
  setScopeMode(scope)
  if (firstRule && selectedEntryId.value) {
    openRulePicker(selectedEntryId.value, previousId)
  }
}

function setScopeMode(scope: SchedulingPolicy['scope']): void {
  if (props.disabled || scopeMode.value === scope) return
  editingModelsId.value = null
  if (scopeMode.value === 'all') allModelsDraft = entries.value
  else {
    selectedModelsDraft = entries.value
    lastRuleId = selectedEntryId.value
  }

  const saved = scope === 'all' ? allModelsDraft : selectedModelsDraft
  if (saved) {
    entries.value = saved
  } else {
    const source = entries.value.find(entry => entry.scope === 'all') ?? entries.value[0]
      ?? createSchedulingPolicy(props.config, scope)
    entries.value = [{
      ...createSchedulingPolicy(props.config, scope),
      priorityMode: 'provider',
      schedulingMode: source.schedulingMode,
      policy: source.policy,
    }]
  }
  scopeMode.value = scope
  const restored = props.dialog && scope === 'selected' && saved
    ? entries.value.find(entry => entry.id === lastRuleId)
    : null
  selectedEntryId.value = restored?.id ?? entries.value[0]?.id ?? null
  expandedId.value = selectedEntryId.value
  publish()
}

function updateEntry(id: string, patch: Partial<SchedulingPolicy>): void {
  if (props.disabled) return
  const current = entries.value.find(entry => entry.id === id)
  if (!current) return
  if (layout.value === 'config-only') selectedEntryId.value = id
  if (Object.entries(patch).every(([field, value]) => current[field as keyof SchedulingPolicy] === value)) return
  entries.value = entries.value.map(entry => {
    if (entry.id !== id) return entry
    const updated = { ...entry, ...patch }
    if (updated.scope === 'selected') {
      updated.models = updated.models.filter(model => !otherModelOwners(id)[model])
    }
    return updated
  })
  publish()
}

function addEntry(): void {
  if (!canAddEntry.value) return
  const previousId = selectedEntryId.value
  editingModelsId.value = null
  const entry = createSchedulingPolicy(props.config)
  entries.value.push(entry)
  selectedEntryId.value = entry.id
  expandedId.value = entry.id
  publish()
  if (props.dialog) openRulePicker(entry.id, previousId)
}

function removeEntry(id: string): void {
  if (props.disabled || entries.value.length === 1) return
  editingModelsId.value = null
  entries.value = entries.value.filter(entry => entry.id !== id)
  if (entries.value.every(entry => entry.scope === 'all')) {
    scopeMode.value = 'all'
    selectedModelsDraft = null
  }
  if (expandedId.value === id) expandedId.value = entries.value[0]?.id ?? null
  if (selectedEntryId.value === id) selectedEntryId.value = entries.value[0]?.id ?? null
  publish()
}

</script>

<style scoped>
.scheduling-toolbar {
  display: grid;
  min-width: 0;
  align-items: end;
  gap: 12px;
}

@media (min-width: 640px) {
  .scheduling-toolbar:not(.scheduling-toolbar--sidebar) {
    grid-template-columns: minmax(0, 300px) minmax(0, 220px);
    column-gap: 20px;
  }

  .scheduling-toolbar--composed {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  }

  .scheduling-toolbar--composed .scheduling-toolbar__leading {
    grid-area: 1 / 1;
  }

  .scheduling-toolbar--composed .scheduling-toolbar__actions {
    grid-area: 1 / 2;
    justify-self: end;
  }

  .scheduling-toolbar--composed .scheduling-toolbar__scope {
    grid-area: 2 / 1 / 3 / -1;
  }
}

@media (min-width: 1280px) {
  .scheduling-toolbar--composed {
    grid-template-columns: minmax(200px, 280px) minmax(190px, 220px) minmax(max-content, 1fr);
  }

  .scheduling-toolbar--composed .scheduling-toolbar__scope {
    grid-area: 1 / 2;
  }

  .scheduling-toolbar--composed .scheduling-toolbar__actions {
    grid-area: 1 / 3;
  }
}

.scheduling-switch {
  display: grid;
  gap: 4px;
  padding: 4px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: color-mix(in oklab, var(--muted) 40%, var(--background));
}

.scheduling-switch__option {
  position: relative;
  display: flex;
  min-width: 0;
  min-height: 38px;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 7px 4px;
  border: 1px solid transparent;
  border-radius: 5px;
  color: color-mix(in oklab, var(--foreground) 75%, var(--muted-foreground));
  font-size: 14px;
  font-weight: 600;
  line-height: 20px;
  letter-spacing: 0;
  cursor: pointer;
  transition: background-color 150ms, border-color 150ms, color 150ms, box-shadow 150ms;
}

.config-only-editor .scheduling-switch {
  gap: 2px;
  padding: 2px;
}

.config-only-editor .scheduling-switch__option {
  min-height: 30px;
  padding: 4px;
  font-size: 13px;
}

.config-only-editor--sidebar .scheduling-switch__option {
  gap: 4px;
  font-size: 12px;
}

.scheduling-switch__option:hover:not(:disabled) {
  background: color-mix(in oklab, var(--primary) 8%, var(--background));
  color: var(--foreground);
}

.scheduling-switch__option[aria-pressed='true'] {
  background: var(--primary);
  color: var(--primary-foreground);
  box-shadow: 0 1px 2px color-mix(in oklab, var(--primary) 20%, transparent);
}

.scheduling-switch__option[aria-pressed='true']:hover:not(:disabled) {
  background: color-mix(in oklab, var(--primary) 92%, black);
  color: var(--primary-foreground);
}

.scheduling-switch__option:focus-visible {
  z-index: 1;
  outline: 2px solid var(--ring);
  outline-offset: 2px;
}

.scheduling-switch__option:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.policy-dialog .scheduling-toolbar__scope {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 0.5rem;
}

.policy-dialog .scheduling-toolbar__scope > * {
  margin: 0;
}

.policy-dialog .scheduling-toolbar__scope .scheduling-switch {
  width: auto;
  min-width: min(13rem, 100%);
}

.policy-dialog .scheduling-switch__option {
  font-size: 0.8125rem;
  font-weight: 500;
  padding-inline: 0.625rem;
  color: var(--policy-caption, var(--muted-foreground));
}

.policy-dialog .scheduling-switch {
  background: var(--muted);
  border-color: transparent;
}

.policy-dialog .scheduling-switch__option:hover:not(:disabled) {
  background: color-mix(in oklab, var(--background) 50%, transparent);
  color: var(--foreground);
}

.policy-dialog .scheduling-switch .scheduling-switch__option[aria-pressed='true'] {
  color: var(--card-foreground);
  background: color-mix(in oklab, var(--background) 75%, var(--popover));
  border-color: var(--border);
  box-shadow: var(--shadow-xs);
}

.policy-dialog [aria-pressed='true'][aria-expanded] > svg {
  color: var(--primary);
}

.strategy-list {
  display: grid;
  gap: 0.375rem;
}

.strategy-choice {
  display: grid;
  grid-template-columns: auto minmax(5rem, auto) minmax(0, 1fr) 1rem;
  align-items: center;
  gap: 0.75rem;
  min-height: 3.25rem;
  padding: 0.625rem 0.875rem;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  color: var(--foreground);
  text-align: left;
  transition: background-color 150ms, border-color 150ms;
}

.strategy-choice > svg {
  color: var(--policy-caption, var(--muted-foreground));
}

.strategy-choice[aria-pressed='false']:hover:not(:disabled) {
  background: color-mix(in oklab, var(--muted) 50%, transparent);
  border-color: var(--input);
}

.strategy-choice[aria-pressed='true'] {
  color: var(--card-foreground);
  background: color-mix(in oklab, var(--primary) 5%, transparent);
  border-color: color-mix(in oklab, var(--primary) 65%, var(--border));
}

.strategy-choice[aria-pressed='true'] > svg {
  color: var(--primary);
}

.model-rule {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 0.25rem 0.625rem 0.625rem;
}

.rule-number {
  flex-shrink: 0;
  min-width: 1.25rem;
  padding: 0.125rem;
  border-radius: 0.375rem;
  background: var(--muted);
  text-align: center;
}

.model-rule--selected {
  border-color: color-mix(in oklab, var(--primary) 55%, var(--border));
}

.model-rule--selected .rule-number {
  color: var(--primary-foreground);
  background: var(--primary);
}

@media (max-width: 639px) {
  .strategy-choice {
    grid-template-columns: auto minmax(0, 1fr) 1rem;
    row-gap: 0.125rem;
  }

  .strategy-choice > svg {
    grid-row: 1 / 3;
  }

  .strategy-description {
    grid-area: 2 / 2;
  }

  .choice-indicator {
    grid-column: 3;
  }

  .policy-dialog .scheduling-switch__option {
    padding-inline: 0.25rem;
  }
}

@media (prefers-reduced-motion: reduce) {
  .strategy-choice,
  .scheduling-switch__option {
    transition: none;
  }
}
</style>

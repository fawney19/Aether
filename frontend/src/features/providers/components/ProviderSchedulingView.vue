<template>
  <section
    class="min-w-0"
    :inert="settingsOpen"
    :aria-label="t('ui.providerSchedulingWorkspace')"
  >
    <div
      v-if="!customDirectory && (groupTabs.length || (!loading && !loadingError))"
      class="group-navigation -mt-2 mb-5 flex min-w-0 items-center gap-3"
    >
      <div
        v-if="groupTabs.length"
        ref="groupTabList"
        role="tablist"
        :aria-label="t('ui.policyGroups')"
        class="scrollbar-thin flex min-w-0 items-center gap-5 overflow-x-auto sm:gap-7"
      >
        <button
          v-for="(tab, index) in groupTabs"
          :id="`provider-group-tab-${tab.id}`"
          :key="tab.id"
          type="button"
          role="tab"
          aria-controls="provider-group-panel"
          :aria-selected="selectedValue === tab.id"
          :tabindex="selectedValue === tab.id || (!selectedValue && index === 0) ? 0 : -1"
          :disabled="busy"
          :title="tab.isDefault ? `${tab.name} ${t('ui.defaulte99c9aa')}` : tab.name"
          class="group-tab relative inline-flex h-11 max-w-full shrink-0 items-center gap-2 px-1 text-sm font-medium text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring disabled:opacity-60 aria-selected:text-foreground"
          @click="changeGroup(tab.id)"
          @keydown="navigateTabs($event, index, 'groups')"
        >
          <Star
            v-if="tab.isDefault"
            aria-hidden="true"
            class="h-3.5 w-3.5 shrink-0 fill-current text-primary"
          />
          <span class="max-w-56 truncate">{{ tab.name }}</span>
          <span
            v-if="tab.isDefault"
            class="sr-only"
          >{{ ' ' + t('ui.defaulte99c9aa') }}</span>
          <span
            v-if="!tab.enabled"
            class="shrink-0 whitespace-nowrap text-xs text-muted-foreground"
          >{{ ' ' + t('ui.disabled9868d7d') }}</span>
          <span
            v-if="selectedValue === tab.id && draftDirty"
            class="h-1.5 w-1.5 shrink-0 rounded-full bg-primary"
            :title="t('ui.unsavedChanges')"
          />
        </button>
      </div>
      <div class="ml-auto flex shrink-0 items-center gap-1">
        <Button
          v-if="draft?.id"
          variant="ghost"
          class="h-9 gap-1.5 rounded-lg px-2 font-medium text-muted-foreground hover:text-primary"
          :disabled="busy"
          :aria-label="t('ui.policyConfiguration')"
          :title="t('ui.policyConfiguration')"
          aria-haspopup="dialog"
          @click="settingsOpen = true"
        >
          <SlidersHorizontal class="h-4 w-4" />
          <span class="hidden sm:inline">{{ t('ui.policyConfiguration') }}</span>
        </Button>
        <Button
          variant="ghost"
          class="h-9 shrink-0 gap-1.5 rounded-lg px-2 font-medium text-muted-foreground hover:text-primary"
          :disabled="busy || isNewDraft"
          :title="t('ui.createGroup')"
          :aria-label="t('ui.createPolicy')"
          @click="openCreate"
        >
          <Plus class="h-4 w-4" />
          <span class="hidden sm:inline">{{ t('ui.createGroup') }}</span>
        </Button>
        <Button
          v-if="draft?.id && draftDirty && !settingsOpen"
          size="sm"
          class="ml-1 gap-1.5 px-2 sm:px-3"
          :disabled="busy"
          :aria-label="t('ui.saveChanges')"
          :title="t('ui.saveChanges')"
          @click="saveDraft"
        >
          <Save class="h-4 w-4" />
          <span class="hidden sm:inline">{{ t('ui.saveChanges') }}</span>
        </Button>
      </div>
    </div>
    <div
      id="provider-group-panel"
      :role="selectedValue && !customDirectory ? 'tabpanel' : undefined"
      :aria-labelledby="selectedValue && !customDirectory ? `provider-group-tab-${selectedValue}` : undefined"
      class="min-w-0"
    >
      <div
        v-if="!draft && !customDirectory"
        class="p-8 text-center"
      >
        <p class="text-sm text-muted-foreground">
          {{ emptyMessage }}
        </p>
        <Button
          v-if="!loading"
          variant="outline"
          class="mt-4"
          @click="loadingError ? refreshGroups() : groups.length ? openGroup(defaultGroupId) : openCreate()"
        >
          {{ loadingError ? t('ui.reload') : groups.length ? t('ui.openDefaultGroup') : t('ui.createPolicyGroup') }}
        </Button>
      </div>
      <div
        class="min-w-0"
        :aria-label="t('ui.providerDirectory')"
      >
        <slot
          :groups="groupTabs"
          :selected="selectedValue"
          :change-group="changeGroup"
          :create-group="openCreate"
          :edit-group="openSettings"
          :retry="refreshGroups"
          :open-default="openDefault"
          :save="saveDraft"
          :discard="reloadCurrentGroup"
          :enabled="draft?.enabled"
          :busy="busy"
          :dirty="draftDirty"
          :saving="saving"
          :failed="!!loadingError"
          :mode="schedulingMode"
        />
      </div>
    </div>

    <!-- The directory updates the selected model's policy even when the dialog is closed. -->
    <Dialog
      :open="settingsOpen"
      :title="isNewDraft ? t('ui.createGroup') : t('ui.policyConfiguration')"
      :persistent="busy || deleteDialogOpen"
      size="3xl"
      keep-mounted
      no-padding
      @update:open="closeSettings"
    >
      <template #header>
        <header class="policy-header flex shrink-0 items-center gap-3 border-b border-border px-4 py-3 sm:px-6 sm:py-4">
          <span class="hidden size-8 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground sm:flex">
            <SlidersHorizontal class="size-[18px]" />
          </span>
          <h2 class="shrink-0 text-base font-semibold sm:text-lg">
            {{ isNewDraft ? t('ui.createGroup') : t('ui.policyConfiguration') }}
          </h2>
          <span
            v-if="activeSection !== 'basic'"
            class="hidden min-w-0 truncate text-sm text-muted-foreground sm:block"
          >{{ draft?.name }}</span>
          <label
            v-if="draft"
            class="ml-auto flex shrink-0 cursor-pointer items-center gap-2 text-sm"
          >
            <span>{{ draft.enabled ? t('ui.enableddfb8022') : t('ui.disabled') }}</span>
            <Switch
              v-model="draft.enabled"
              :disabled="busy"
              :aria-label="t('ui.enablePolicy')"
            />
          </label>
          <span class="h-4 w-px bg-border" />
          <Button
            variant="ghost"
            size="icon"
            class="size-8 shrink-0 rounded-lg text-muted-foreground"
            :disabled="busy"
            :aria-label="t('ui.close')"
            @click="closeSettings"
          >
            <X class="size-4" />
          </Button>
        </header>
      </template>
      <div
        v-if="draft"
        id="provider-policy-editor"
        class="policy-workspace"
        :aria-label="t('ui.policyGroupsAndSchedulingConfiguration')"
      >
        <div
          ref="settingsTabList"
          role="tablist"
          class="policy-tabs"
          :aria-orientation="wideSettings ? 'vertical' : 'horizontal'"
          :aria-label="t('ui.policyConfiguration')"
        >
          <button
            v-for="(section, index) in settingsSections"
            :id="`policy-tab-${section.id}`"
            :key="section.id"
            type="button"
            role="tab"
            class="policy-tab"
            :aria-label="section.label"
            :aria-selected="activeSection === section.id"
            :aria-controls="`policy-panel-${section.id}`"
            :tabindex="activeSection === section.id ? 0 : -1"
            @click="activeSection = section.id"
            @keydown="navigateTabs($event, index, 'settings')"
          >
            <component
              :is="section.icon"
              class="hidden size-4 shrink-0 sm:block"
            />
            {{ section.label }}
            <span
              v-if="section.invalid"
              class="size-1.5 shrink-0 rounded-full bg-[var(--color-error)]"
              :title="section.invalid"
            />
          </button>
        </div>
        <section
          v-show="activeSection === 'basic'"
          id="policy-panel-basic"
          class="policy-panel"
          role="tabpanel"
          aria-labelledby="policy-tab-basic"
        >
          <div
            ref="groupMetadata"
            class="min-w-0 space-y-4 border-b border-border pb-4"
            :aria-label="t('ui.groupInformation')"
            :inert="busy"
          >
            <div class="grid min-w-0 grid-cols-[minmax(0,1fr)_minmax(6rem,30%)] items-end gap-4">
              <label class="min-w-0 space-y-1.5 text-sm font-medium text-foreground">
                <span>{{ t('ui.policyName') }}</span>
                <Input
                  v-model="draft.name"
                  size="sm"
                  class="h-9 min-w-0 rounded-lg bg-transparent font-normal"
                  :aria-label="t('ui.policyName')"
                  :placeholder="t('ui.groupName')"
                  :disabled="busy"
                />
              </label>
              <label class="min-w-0 space-y-1.5 text-sm font-medium text-foreground">
                <span>{{ t('ui.groupMultiplier') }}</span>
                <span class="relative block">
                  <Input
                    :model-value="billingMultiplierInput"
                    type="number"
                    min="0"
                    step="any"
                    size="sm"
                    class="h-9 min-w-0 rounded-lg bg-transparent pr-7 font-normal tabular-nums"
                    :aria-label="t('ui.groupMultiplier')"
                    :aria-invalid="Boolean(billingMultiplierError)"
                    :aria-describedby="billingMultiplierError ? 'group-billing-multiplier-error' : undefined"
                    :disabled="busy"
                    @update:model-value="updateBillingMultiplier"
                  />
                  <span class="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-muted-foreground">{{ t('ui.multiplierSuffix') }}</span>
                </span>
              </label>
            </div>
            <div class="flex flex-wrap items-center justify-between gap-2 text-sm text-foreground">
              <label class="flex cursor-pointer items-center gap-2">
                <span>{{ t('ui.visibleToUsers') }}</span>
                <Switch
                  v-model="draft.config_json.user_visible"
                  :disabled="busy"
                  :aria-label="t('ui.visibleToUsers')"
                />
              </label>
              <Button
                variant="ghost"
                class="h-8 gap-1.5 rounded-lg px-2 text-[13px] font-medium"
                :disabled="busy"
                :title="draft.is_system_default ? t('ui.removeAsSystemDefaultTakesEffectAfterSaving') : t('ui.setAsSystemDefaultTakesEffectAfterSaving')"
                :aria-label="t('ui.setAsSystemDefault')"
                :aria-pressed="draft.is_system_default"
                @click="draft.is_system_default = !draft.is_system_default"
              >
                <Star
                  class="h-4 w-4"
                  :class="draft.is_system_default ? 'fill-current text-primary' : 'text-muted-foreground'"
                />
                {{ draft.is_system_default ? t('ui.systemDefault') : t('ui.setAsSystemDefault') }}
              </Button>
            </div>
            <p
              v-if="billingMultiplierError"
              id="group-billing-multiplier-error"
              class="text-xs text-destructive"
            >
              {{ billingMultiplierError }}
            </p>
          </div>
          <RoutingSchedulingPolicyEditor
            :key="draftGeneration"
            ref="routingSchedulingPolicyEditor"
            :config="draft.config_json"
            :initial-selection="initialSchedulingSelection ?? undefined"
            :refresh-revision="providerRevision"
            :global-models="globalModels"
            :loading-models="loadingGlobalModels"
            :models-error="globalModelsError"
            :disabled="busy"
            :hidden="!settingsOpen || activeSection !== 'basic'"
            :aria-busy="saving"
            class="mt-5"
            dialog
            :aria-label="t('ui.policySchedulingConfiguration')"
            layout="config-only"
            sidebar
            @update:config="updateDraftConfig"
            @validity-change="routingSchedulingValid = $event"
            @selection-change="activePolicy = $event"
            @reload-models="loadGlobalModels()"
            @inspect-provider="emit('inspect-provider', $event)"
          />
        </section>
        <section
          v-show="activeSection === 'advanced'"
          id="policy-panel-advanced"
          class="policy-panel"
          role="tabpanel"
          aria-labelledby="policy-tab-advanced"
          :inert="busy"
        >
          <div class="divide-y divide-border">
            <div
              class="flex items-center justify-between gap-4 py-4 text-sm first:pt-0 last:pb-0"
              data-testid="keep-priority-on-conversion"
            >
              <div class="min-w-0 space-y-1">
                <div class="flex items-center gap-1.5">
                  <span class="font-medium">{{ t('ui.keepPriorityOnFormatConversion') }}</span>
                  <HelpHint
                    portal
                    :label="t('ui.keepPriorityOnFormatConversion')"
                    :text="t('ui.whenEnabledCandidatesRequiringApiFormatConversionAreNotRanked')"
                  />
                </div>
                <p class="text-xs leading-5 text-muted-foreground">
                  {{ t('ui.formatConversionPrioritySummary') }}
                </p>
              </div>
              <Switch
                :model-value="keepPriorityOnConversion"
                :disabled="saving"
                :aria-label="t('ui.keepPriorityOnFormatConversion')"
                @update:model-value="updateKeepPriorityOnConversion"
              />
            </div>
            <div
              class="flex items-center justify-between gap-4 py-4 text-sm first:pt-0 last:pb-0"
              data-testid="strict-format-conversion"
            >
              <div class="min-w-0 space-y-1">
                <div class="flex items-center gap-1.5">
                  <span class="font-medium">{{ t('ui.strictFormatConversion') }}</span>
                  <HelpHint
                    portal
                    :label="t('ui.strictFormatConversion')"
                    :text="t('ui.strictFormatConversionHelp')"
                  />
                </div>
                <p class="text-xs leading-5 text-muted-foreground">
                  {{ t('ui.strictConversionSummary') }}
                </p>
              </div>
              <Switch
                :model-value="draft.config_json.default_policy.strict_format_conversion"
                :disabled="saving"
                :aria-label="t('ui.strictFormatConversion')"
                @update:model-value="updateExecutionPolicy('strict_format_conversion', $event)"
              />
            </div>
            <div
              class="flex items-center justify-between gap-4 py-4 text-sm first:pt-0 last:pb-0"
              data-testid="cf-heartbeat"
            >
              <div class="min-w-0 space-y-1">
                <div class="flex items-center gap-1.5">
                  <span class="font-medium">{{ t('ui.cfKeepalive') }}</span>
                  <HelpHint
                    portal
                    :label="t('ui.cfKeepalive')"
                    :text="t('ui.forSynchronousImageGenerationAndStandardNonStreamingTextFailures')"
                  />
                </div>
                <p class="text-xs leading-5 text-muted-foreground">
                  {{ t('ui.heartbeatSummary') }}
                </p>
              </div>
              <Switch
                :model-value="cfHeartbeat"
                :disabled="saving"
                :aria-label="t('ui.cfKeepalive')"
                @update:model-value="updateExecutionPolicy('enable_cf_heartbeat', $event)"
              />
            </div>
            <div
              class="flex items-center justify-between gap-4 py-4 text-sm first:pt-0 last:pb-0"
              data-testid="cyber-continue-failover"
            >
              <div class="min-w-0 space-y-1">
                <div class="flex items-center gap-1.5">
                  <span class="font-medium">{{ t('ui.failOverOnCyberErrors') }}</span>
                  <HelpHint
                    portal
                    :label="t('ui.failOverOnCyberErrors')"
                    :text="t('ui.continueFailoverIfACyberPolicyErrorOccursBeforeThe')"
                  />
                </div>
                <p class="text-xs leading-5 text-muted-foreground">
                  {{ t('ui.cyberFailoverSummary') }}
                </p>
              </div>
              <Switch
                :model-value="cyberContinueFailover"
                :disabled="saving"
                :aria-label="t('ui.failOverOnCyberErrors')"
                @update:model-value="updateExecutionPolicy('cyber_continue_failover', $event)"
              />
            </div>
            <div
              class="flex items-center justify-between gap-4 py-4 text-sm first:pt-0 last:pb-0"
              data-testid="cancel-on-client-disconnect"
            >
              <div class="min-w-0 space-y-1">
                <div class="flex items-center gap-1.5">
                  <span class="font-medium">{{ t('ui.abortImmediatelyOnClientCancellation') }}</span>
                  <HelpHint
                    portal
                    :label="t('ui.abortImmediatelyOnClientCancellation')"
                    :text="t('ui.offByDefaultAfterClientCancellationOrDisconnectionTheServer')"
                  />
                </div>
                <p class="text-xs leading-5 text-muted-foreground">
                  {{ t('ui.clientCancellationSummary') }}
                </p>
              </div>
              <Switch
                :model-value="cancelOnClientDisconnect"
                :disabled="saving"
                :aria-label="t('ui.abortImmediatelyOnClientCancellation')"
                @update:model-value="updateExecutionPolicy('cancel_on_client_disconnect', $event)"
              />
            </div>
          </div>
        </section>
        <section
          v-show="activeSection === 'failover'"
          id="policy-panel-failover"
          class="policy-panel"
          role="tabpanel"
          aria-labelledby="policy-tab-failover"
          :inert="busy"
        >
          <RoutingFailoverPolicyEditor
            :key="draftGeneration"
            ref="routingFailoverPolicyEditor"
            :model-value="draft.config_json.default_policy"
            :disabled="saving"
            sidebar
            @update:model-value="updateRoutingFailoverPolicy"
            @pending-change="routingFailoverPending = $event"
          >
            <template #limits-extra>
              <label
                class="min-w-0 space-y-1.5 text-xs"
                data-testid="sticky-key-attempts"
              >
                <span>{{ t('ui.errorRetryCount') }}</span>
                <Input
                  :model-value="invalidStickyKeyInput ?? stickyKeyAttempts"
                  class="rounded-lg bg-transparent"
                  type="number"
                  min="0"
                  :max="MAX_STICKY_KEY_ATTEMPTS"
                  :aria-invalid="invalidStickyKeyInput !== null"
                  :aria-describedby="invalidStickyKeyInput !== null ? 'sticky-key-attempts-error' : undefined"
                  :disabled="saving"
                  :aria-label="t('ui.errorRetryCount')"
                  @update:model-value="updateStickyKeyAttempts"
                />
                <span
                  v-if="invalidStickyKeyInput !== null"
                  id="sticky-key-attempts-error"
                  class="text-destructive"
                  role="alert"
                >
                  {{ t('ui.invalidStickyKeyAttempts') }}
                </span>
              </label>
            </template>
          </RoutingFailoverPolicyEditor>
        </section>
      </div>
      <div
        v-if="saveConflict"
        role="alert"
        class="m-3 flex flex-wrap items-center gap-x-6 gap-y-2 rounded-lg border border-amber-500/30 bg-amber-500/5 p-3 text-sm"
      >
        <span>{{ t('ui.theGroupWasUpdatedByAnotherOperationYourChangesHave') }}</span>
        <Button
          variant="outline"
          size="sm"
          :disabled="busy"
          :aria-label="t('ui.reloadGroup')"
          @click="reloadCurrentGroup"
        >
          {{ t('ui.reloadGroup') }}
        </Button>
      </div>
      <template #footer>
        <div class="policy-actions flex w-full min-w-0 items-center gap-2">
          <Button
            v-if="draft?.id"
            variant="ghost"
            size="sm"
            class="gap-1.5 px-2 text-[var(--policy-caption)] hover:text-[var(--color-error)]"
            :disabled="busy"
            :title="t('ui.deletePolicyGroup')"
            :aria-label="t('ui.deletePolicy')"
            @click="deleteDialogOpen = true"
          >
            <Trash2 class="h-4 w-4" />
            <span class="hidden sm:inline">{{ t('ui.deleteGroup') }}</span>
          </Button>
          <Button
            variant="ghost"
            size="sm"
            class="ml-auto font-medium"
            :disabled="busy"
            @click="closeSettings"
          >
            {{ isNewDraft ? t('common.cancel') : t('ui.returnToProviderList') }}
          </Button>
          <Button
            size="sm"
            class="gap-1.5 px-4 disabled:bg-muted disabled:text-[var(--policy-caption)] disabled:opacity-100"
            :disabled="!canSaveDraft"
            :title="billingMultiplierError ?? (!routingSchedulingValid ? t('ui.selectTheApplicableModelsFirst') : undefined)"
            :aria-label="t('ui.saveScheduling')"
            :aria-busy="saving"
            @click="saveDraft"
          >
            <Save
              class="h-4 w-4"
              :class="{ 'animate-pulse': saving }"
            />
            {{ saving ? t('ui.saving6bdb443') : isNewDraft ? t('ui.createGroup') : t('ui.saveChanges') }}
          </Button>
        </div>
      </template>
    </Dialog>
    <AlertDialog
      v-model="deleteDialogOpen"
      type="destructive"
      :title="t('ui.deleteRoutingPolicy')"
      :description="t('ui.deleteSchedulingPolicyValueThisCannotBeUndone', { name: draft?.name ?? '' })"
      :confirm-text="t('ui.delete')"
      :loading="deleting"
      @confirm="confirmDeleteDraft"
    />
  </section>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'

import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { onBeforeRouteLeave, onBeforeRouteUpdate, useRoute, useRouter, type RouteLocationNormalized } from 'vue-router'
import { useMediaQuery } from '@vueuse/core'
import { GitBranch, LayoutGrid, Plus, Save, Settings2, SlidersHorizontal, Star, Trash2, X } from 'lucide-vue-next'
import { Button, Dialog, Input, Switch } from '@/components/ui'
import { AlertDialog } from '@/components/common'
import HelpHint from '@/components/common/HelpHint.vue'
import type {
  RoutingFailoverPolicy,
  RoutingGroupConfig,
  RoutingModelPolicy,
  RoutingPriorityMode,
  RoutingSchedulingMode,
} from '@/types/routing'
import {
  DEFAULT_STICKY_KEY_ATTEMPTS,
  DEFAULT_ROUTING_POLICY_MODEL,
  createEmptyModelPolicy,
  createEmptyRoutingGroupConfig,
  MAX_STICKY_KEY_ATTEMPTS,
  parseStickyKeyAttempts,
  parseBillingMultiplier,
} from '@/features/routing/utils/routingPolicy'
import RoutingFailoverPolicyEditor from '@/features/routing/components/RoutingFailoverPolicyEditor.vue'
import RoutingSchedulingPolicyEditor from '@/features/routing/components/RoutingSchedulingPolicyEditor.vue'
import { normalizeProviderSchedulingConfig } from '@/features/routing/utils/schedulingPolicies'
import { normalizeRoutingFailoverPolicy, validateRoutingFailoverPolicy } from '@/features/routing/utils/routingFailover'
import { createRoutingGroup, deleteRoutingGroup, listRoutingGroups, updateRoutingGroup, type RoutingGroupRecord } from '@/api/routingProfiles'
import { getGlobalModels, type GlobalModelResponse } from '@/api/globalModels'
import { useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import { parseApiError } from '@/utils/errorParser'
import { log } from '@/utils/logger'

const props = withDefaults(defineProps<{
  providerRevision?: number
  customDirectory?: boolean
  readOnly?: boolean
}>(), { providerRevision: 0 })

function openDefault() { openGroup(defaultGroupId.value) }
function openSettings() {
  if (draft.value?.id && !props.readOnly && !busy.value) settingsOpen.value = true
}

const emit = defineEmits<{
  'inspect-provider': [providerId: string]
  saved: []
  'context-change': [context: { groupId: string | null; groupName: string; config: RoutingGroupConfig | null; busy: boolean; activePolicy: SchedulingSelection | null; providerModelIds: string[] | undefined; priorityMode: RoutingPriorityMode; schedulingMode: RoutingSchedulingMode }]
}>()

const { t } = useI18n()

interface SchedulingSelection {
  id?: string | null
  policy: RoutingModelPolicy | null
  priorityMode: RoutingPriorityMode
  schedulingMode: RoutingSchedulingMode
  scope: 'all' | 'selected'
  modelNames: string[]
}

interface RoutingGroupDraft {
  id?: string
  version: number
  name: string
  enabled: boolean
  is_system_default: boolean
  config_json: RoutingGroupConfig
}

const { success, error: showError } = useToast()
const { confirm } = useConfirm()
const route = useRoute()
const router = useRouter()
const groups = ref<RoutingGroupRecord[]>([])
const draft = ref<RoutingGroupDraft | null>(null)
const activePolicy = ref<SchedulingSelection | null>(null)
const initialSchedulingSelection = ref<Pick<SchedulingSelection, 'id' | 'scope' | 'modelNames'> | null>(null)
const routingSchedulingPolicyEditor = ref<{ updateSelectedPolicy: (policy: RoutingModelPolicy) => void } | null>(null)
const providerModelIds = computed(() => activePolicy.value?.scope === 'selected'
  ? globalModels.value.filter(model => activePolicy.value?.modelNames.includes(model.name)).map(model => model.id)
  : undefined)
const routingFailoverPolicyEditor = ref<{ commitJsonDrafts: () => boolean } | null>(null)
const routingFailoverPending = ref(false)
const routingSchedulingValid = ref(true)
const savedDraftSnapshot = ref<string | null>(null)
const globalModels = ref<GlobalModelResponse[]>([])
const loadingGlobalModels = ref(false)
const globalModelsError = ref<string | null>(null)
const loading = ref(true)
const loadingError = ref<string | null>(null)
const saving = ref(false)
const saveConflict = ref(false)
const deleting = ref(false)
const busy = computed(() => loading.value || saving.value || deleting.value)
const billingMultiplierInput = ref('1')
const invalidStickyKeyInput = ref<string | null>(null)
const draftGeneration = ref(0)
const groupMetadata = ref<HTMLElement | null>(null)
const settingsOpen = ref(false)
let previousGroupId: string | null = null
const settingsTabList = ref<HTMLElement | null>(null)
const wideSettings = useMediaQuery('(min-width: 700px)')
const activeSection = ref<'basic' | 'advanced' | 'failover'>('basic')
const deleteDialogOpen = ref(false)
let internalNavigation = false
let discardConfirmation: Promise<boolean> | null = null

const routeGroupId = computed(() => queryToString(route.query.group))
const defaultGroupId = computed(() => groups.value.find(group => group.is_system_default)?.id ?? groups.value[0]?.id ?? null)
const isNewDraft = computed(() => draft.value != null && !draft.value.id)
const selectedValue = computed(() => isNewDraft.value ? 'new' : draft.value?.id ?? '')
const groupTabList = ref<HTMLElement | null>(null)
const groupTabs = computed(() => {
  const tabs = groups.value.map(group => ({
    id: group.id,
    name: group.name,
    isDefault: group.is_system_default,
    enabled: group.enabled,
  }))
  if (isNewDraft.value) tabs.push({ id: 'new', name: t('ui.createPolicy'), isDefault: false, enabled: true })
  return tabs
})
const priorityMode = 'provider' as const
const schedulingMode = computed(() => activePolicy.value?.schedulingMode ?? draft.value?.config_json.default_policy.scheduling_mode ?? 'cache_affinity')
const emptyMessage = computed(() => loading.value ? t('ui.loadingRoutingPolicies') : loadingError.value ?? (groups.value.length ? t('ui.routingPolicyNotFound') : t('providers.migration.noSchedulingPoliciesYetf0577d')))
const keepPriorityOnConversion = computed(() => draft.value?.config_json.default_policy.keep_priority_on_conversion ?? false)
const stickyKeyAttempts = computed(() => draft.value?.config_json.default_policy.sticky_key_attempts ?? DEFAULT_STICKY_KEY_ATTEMPTS)
const cfHeartbeat = computed(() => draft.value?.config_json.default_policy.enable_cf_heartbeat ?? false)
const cyberContinueFailover = computed(() => draft.value?.config_json.default_policy.cyber_continue_failover ?? false)
const cancelOnClientDisconnect = computed(() => draft.value?.config_json.default_policy.cancel_on_client_disconnect ?? false)
const billingMultiplierError = computed(() => parseBillingMultiplier(billingMultiplierInput.value) == null ? t('providers.migration.groupMultiplierMustBeA3664f4') : null)
const draftDirty = computed(() => draft.value != null && (Boolean(billingMultiplierError.value) || invalidStickyKeyInput.value !== null || routingFailoverPending.value || savedDraftSnapshot.value !== draftSnapshotValue(draft.value)))
const canSaveDraft = computed(() => Boolean(draft.value) && !busy.value && draftDirty.value && routingSchedulingValid.value && !billingMultiplierError.value && invalidStickyKeyInput.value === null)

const settingsSections = computed(() => [
  {
    id: 'basic', label: t('ui.basicSettings'), icon: LayoutGrid,
    invalid: billingMultiplierError.value ?? (!routingSchedulingValid.value && t('ui.selectTheApplicableModelsFirst')),
  },
  { id: 'advanced', label: t('ui.advancedSettings'), icon: Settings2, invalid: false },
  {
    id: 'failover', label: t('ui.failover'), icon: GitBranch,
    invalid: invalidStickyKeyInput.value !== null && t('ui.invalidStickyKeyAttempts'),
  },
] as const)

async function closeSettings(): Promise<void> {
  if (busy.value || deleteDialogOpen.value) return
  if (!isNewDraft.value) {
    settingsOpen.value = false
    return
  }
  // Cancel a new draft through the same guard as a tab switch, returning to the original group.
  const previous = groups.value.find(group => group.id === previousGroupId)
  await router.replace({
    name: 'ProviderManagement',
    query: { ...route.query, group: previous?.id ?? defaultGroupId.value ?? undefined },
  })
}

watch(settingsOpen, open => {
  if (open) {
    settingsTabList.value?.querySelector<HTMLButtonElement>('[aria-selected="true"]')?.focus({ preventScroll: true })
    settingsTabList.value?.parentElement?.querySelectorAll('[role="tabpanel"]').forEach(panel => {
      panel.scrollTop = 0
    })
  } else {
    activeSection.value = 'basic'
    groupTabList.value?.querySelector<HTMLButtonElement>('[aria-selected="true"]')?.focus({ preventScroll: true })
  }
}, { flush: 'post' })

function queryToString(value: unknown): string | null {
  if (Array.isArray(value)) return typeof value[0] === 'string' ? value[0] : null
  return typeof value === 'string' ? value : null
}

function normalizeRecord(group: RoutingGroupRecord): RoutingGroupRecord {
  return { ...group, sort_order: Number.isFinite(group.sort_order) ? group.sort_order : 0, config_json: normalizeProviderSchedulingConfig(group.config_json) }
}

function sortGroups(items: RoutingGroupRecord[]): RoutingGroupRecord[] {
  return [...items].sort((left, right) => {
    if (left.enabled !== right.enabled) return left.enabled ? -1 : 1
    return left.sort_order - right.sort_order || left.name.localeCompare(right.name) || left.id.localeCompare(right.id)
  })
}

function cloneConfig(config: RoutingGroupConfig): RoutingGroupConfig {
  return normalizeProviderSchedulingConfig(JSON.parse(JSON.stringify(config)) as Partial<RoutingGroupConfig>)
}

function draftSnapshotValue(value: RoutingGroupDraft): string {
  const config = cloneConfig(value.config_json)
  // The editor materializes the implicit all-models policy on the first strategy change.
  if (!config.model_policies.length) {
    config.model_policies.push(createEmptyModelPolicy(DEFAULT_ROUTING_POLICY_MODEL))
  }
  return JSON.stringify({ name: value.name.trim(), enabled: value.enabled, is_system_default: value.is_system_default, config_json: config })
}

function resetEditors(): void {
  invalidStickyKeyInput.value = null
  activePolicy.value = null
  initialSchedulingSelection.value = null
  saveConflict.value = false
  draftGeneration.value += 1
  routingFailoverPending.value = false
  routingSchedulingValid.value = true
  deleteDialogOpen.value = false
}

function selectGroup(group: RoutingGroupRecord, preserveSelection = false): void {
  const selection = preserveSelection ? activePolicy.value : null
  resetEditors()
  initialSchedulingSelection.value = selection
    ? { id: selection.id, scope: selection.scope, modelNames: [...selection.modelNames] }
    : null
  draft.value = { id: group.id, version: group.version, name: group.name, enabled: group.enabled, is_system_default: group.is_system_default, config_json: cloneConfig(group.config_json) }
  billingMultiplierInput.value = String(draft.value.config_json.billing_multiplier)
  savedDraftSnapshot.value = draftSnapshotValue(draft.value)
}

function openCreate(): void {
  if (props.readOnly || busy.value || isNewDraft.value) return
  openGroup('new')
}

function startNewDraft(): void {
  previousGroupId = draft.value?.id ?? null
  settingsOpen.value = true
  resetEditors()
  draft.value = { version: 0, name: '', enabled: true, is_system_default: groups.value.length === 0, config_json: createEmptyRoutingGroupConfig() }
  billingMultiplierInput.value = '1'
  savedDraftSnapshot.value = draftSnapshotValue(draft.value)
  void nextTick(() => {
    groupMetadata.value?.scrollIntoView?.({ block: 'nearest' })
    groupMetadata.value?.querySelector<HTMLInputElement>(`[aria-label="${t('ui.policyName')}"]`)?.focus()
  })
}

function clearDraft(): void {
  settingsOpen.value = false
  resetEditors()
  draft.value = null
  savedDraftSnapshot.value = null
}

function syncRouteState(): void {
  if (loading.value) return
  if (routeGroupId.value === 'new' && props.readOnly) {
    if (defaultGroupId.value) openDefault()
    else clearDraft()
    return
  }
  if (routeGroupId.value === 'new') {
    if (!isNewDraft.value) startNewDraft()
    return
  }
  const group = groups.value.find(item => item.id === (routeGroupId.value ?? defaultGroupId.value))
  if (!group) { clearDraft(); return }
  if (draft.value?.id !== group.id) {
    settingsOpen.value = false
    selectGroup(group)
  }
}
function openGroup(groupId: string | null): void {
  if (busy.value) return
  void router.push({ name: 'ProviderManagement', query: { ...route.query, view: undefined, group: groupId ?? undefined } })
}

function changeGroup(value: string): void {
  // The route guard owns the switch; keep the controlled value until navigation succeeds.
  if (value !== selectedValue.value) openGroup(value)
}

function navigateTabs(event: KeyboardEvent, index: number, list: 'groups' | 'settings'): void {
  const vertical = list === 'settings' && wideSettings.value
  const tabList = list === 'settings' ? settingsTabList.value : groupTabList.value
  const tabs = tabList?.querySelectorAll<HTMLButtonElement>('[role="tab"]')
  if (!tabs?.length) return
  const count = tabs.length
  let target: number
  switch (event.key) {
    case vertical ? 'ArrowUp' : 'ArrowLeft': target = (index + count - 1) % count; break
    case vertical ? 'ArrowDown' : 'ArrowRight': target = (index + 1) % count; break
    case 'Home': target = 0; break
    case 'End': target = count - 1; break
    default: return
  }
  event.preventDefault()
  // Only Enter or Space activates the focused group and can prompt to discard a draft.
  tabs[target]?.focus()
  if (list === 'settings') tabs[target]?.click()
}

watch([selectedValue, groupTabs], () => {
  const list = groupTabList.value
  if (!list || list.scrollWidth <= list.clientWidth) return
  list.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
}, { flush: 'post' })

async function confirmDiscard(): Promise<boolean> {
  if (!draftDirty.value) return true
  if (!discardConfirmation) {
    discardConfirmation = confirm({ title: t('providers.migration.unsavedSchedulingChangesb7663a'), message: t('providers.migration.leavingWillDiscardUnsavedChanges2eb7b5'), confirmText: t('providers.migration.discardChangesAndLeavec77a61'), cancelText: t('providers.migration.continueEditing3a481b'), variant: 'warning' })
      .finally(() => { discardConfirmation = null })
  }
  return discardConfirmation
}

async function guardNavigation(to: RouteLocationNormalized): Promise<boolean> {
  if (internalNavigation) return true
  const targetGroup = queryToString(to.query.group) ?? defaultGroupId.value
  const staysOnDraft = to.name === 'ProviderManagement' && targetGroup === selectedValue.value
  if (staysOnDraft) return true
  if (busy.value) {
    showError(t('providers.migration.savingSchedulingSettingsWaitBefore6c38e9'))
    return false
  }
  return confirmDiscard()
}

onBeforeRouteUpdate(guardNavigation)
onBeforeRouteLeave(guardNavigation)

function preventUnload(event: BeforeUnloadEvent): void {
  if (!draftDirty.value && !busy.value) return
  event.preventDefault()
  event.returnValue = ''
}

function updateDraftConfig(value: RoutingGroupConfig): void {
  if (draft.value) draft.value.config_json = normalizeProviderSchedulingConfig(value)
}

function updateBillingMultiplier(value: string | number): void {
  if (!draft.value || busy.value) return
  billingMultiplierInput.value = String(value)
  const parsed = parseBillingMultiplier(value)
  if (parsed != null) draft.value.config_json.billing_multiplier = parsed
}

function updatePriorityPolicy(policy: RoutingModelPolicy): void {
  if (busy.value) return
  routingSchedulingPolicyEditor.value?.updateSelectedPolicy(policy)
}

function updateStickyKeyAttempts(value: string | number): void {
  if (!draft.value) return
  const parsed = parseStickyKeyAttempts(value)
  invalidStickyKeyInput.value = parsed === null ? String(value) : null
  if (parsed !== null) updateDraftConfig({ ...draft.value.config_json, default_policy: { ...draft.value.config_json.default_policy, sticky_key_attempts: parsed } })
}

function updateKeepPriorityOnConversion(value: boolean): void {
  if (!draft.value) return
  updateDraftConfig({ ...draft.value.config_json, default_policy: { ...draft.value.config_json.default_policy, keep_priority_on_conversion: value } })
}

function updateExecutionPolicy(field: 'enable_cf_heartbeat' | 'cyber_continue_failover' | 'cancel_on_client_disconnect' | 'strict_format_conversion', value: boolean): void {
  if (!draft.value) return
  updateDraftConfig({ ...draft.value.config_json, default_policy: { ...draft.value.config_json.default_policy, [field]: value } })
}

function updateRoutingFailoverPolicy(value: RoutingFailoverPolicy): void {
  if (draft.value) Object.assign(draft.value.config_json.default_policy, normalizeRoutingFailoverPolicy(value))
}

function replaceGroup(group: RoutingGroupRecord, select: boolean, preserveSelection = false): void {
  const normalized = normalizeRecord(group)
  const otherGroups = groups.value.filter(item => item.id !== normalized.id).map(item => normalized.is_system_default ? { ...item, is_system_default: false } : item)
  groups.value = sortGroups([...otherGroups, normalized])
  if (select) selectGroup(normalized, preserveSelection)
}

async function refreshGroups(): Promise<void> {
  const preservedDraft = draft.value
  loading.value = true
  loadingError.value = null
  try {
    const response = await listRoutingGroups()
    groups.value = sortGroups(response.items.map(normalizeRecord))
  } catch (err) {
    loadingError.value = parseApiError(err, t('providers.migration.failedToLoadSchedulingPolicy9cfb4b'))
    showError(loadingError.value)
    log.error('加载调度策略失败:', err)
  } finally {
    loading.value = false
    if (!preservedDraft) syncRouteState()
  }
}

async function reloadCurrentGroup(): Promise<void> {
  if (busy.value || !draft.value?.id) return
  if (draftDirty.value && !await confirm({ title: t('providers.migration.reloadTheLatestGroup6a36ee'), message: t('providers.migration.reloadingWillDiscardYourUnsaved6b357f'), confirmText: t('providers.migration.discardChangesAndReload49bf36'), cancelText: t('providers.migration.keepChanges3d1dcc'), variant: 'warning' })) return
  const groupId = draft.value.id
  await refreshGroups()
  if (loadingError.value) return
  const group = groups.value.find(item => item.id === groupId)
  if (group) selectGroup(group)
  else { clearDraft(); syncRouteState() }
}

async function loadGlobalModels(options: { cacheTtlMs?: number } = {}): Promise<void> {
  loadingGlobalModels.value = true
  globalModelsError.value = null
  try {
    const response = await getGlobalModels({ limit: 1000, is_active: true }, { cacheTtlMs: options.cacheTtlMs ?? 0 })
    globalModels.value = response.models ?? []
  } catch (err) {
    globalModels.value = []
    globalModelsError.value = parseApiError(err, t('ui.failedToLoadGlobalModels'))
    log.error('加载全局模型失败:', err)
  } finally {
    loadingGlobalModels.value = false
  }
}

async function saveDraft(): Promise<boolean> {
  if (props.readOnly || !draft.value || busy.value) return false
  const name = draft.value.name.trim()
  if (!name) {
    settingsOpen.value = true
    activeSection.value = 'basic'
    await nextTick()
    groupMetadata.value?.scrollIntoView?.({ block: 'nearest' })
    groupMetadata.value?.querySelector<HTMLInputElement>(`[aria-label="${t('ui.policyName')}"]`)?.focus()
    showError(t('providers.migration.policyNameCannotBeEmpty384f05'))
    return false
  }
  if (billingMultiplierError.value) {
    settingsOpen.value = true
    activeSection.value = 'basic'
    await nextTick()
    groupMetadata.value?.scrollIntoView?.({ block: 'nearest' })
    groupMetadata.value?.querySelector<HTMLInputElement>(`[aria-label="${t('ui.groupMultiplier')}"]`)?.focus()
    showError(billingMultiplierError.value)
    return false
  }
  if (routingFailoverPolicyEditor.value && !routingFailoverPolicyEditor.value.commitJsonDrafts()) {
    settingsOpen.value = true
    activeSection.value = 'failover'
    return false
  }
  const failoverError = validateRoutingFailoverPolicy(draft.value.config_json.default_policy)
  if (failoverError || invalidStickyKeyInput.value !== null) {
    settingsOpen.value = true
    activeSection.value = 'failover'
    showError(failoverError ?? t('ui.invalidStickyKeyAttempts'))
    return false
  }
  if (!routingSchedulingValid.value) {
    settingsOpen.value = true
    activeSection.value = 'basic'
    showError(t('providers.migration.selectApplicableModelsForEverycdf617'))
    return false
  }
  const targetGroupId = draft.value.id
  const submittedGeneration = draftGeneration.value
  const submittedSnapshot = draftSnapshotValue(draft.value)
  const config = cloneConfig(draft.value.config_json)
  const savedGroup = groups.value.find(group => group.id === targetGroupId)
  const configChanged = !savedGroup || JSON.stringify(config) !== JSON.stringify(savedGroup.config_json)
  const payload = { name, enabled: draft.value.enabled, is_system_default: draft.value.is_system_default, ...(configChanged ? { config_json: config } : {}) }
  const expectedVersion = draft.value.version
  saving.value = true
  try {
    const saved = targetGroupId
      ? await updateRoutingGroup(targetGroupId, { ...payload, expected_version: expectedVersion })
      : await createRoutingGroup({ ...payload, sort_order: groups.value.length })
    const unchanged = draftGeneration.value === submittedGeneration && draft.value?.id === targetGroupId && draftSnapshotValue(draft.value) === submittedSnapshot
    replaceGroup(saved, unchanged, true)
    if (!targetGroupId) {
      // Retain any newer edits while attaching the server ID, so retries update the created group.
      if (!unchanged && draft.value && draftGeneration.value === submittedGeneration && !draft.value.id) {
        draft.value.id = saved.id
        draft.value.version = saved.version
        savedDraftSnapshot.value = draftSnapshotValue({ ...saved, config_json: cloneConfig(saved.config_json) })
      }
      internalNavigation = true
      try { await router.replace({ name: 'ProviderManagement', query: { ...route.query, view: undefined, group: saved.id } }) }
      finally { internalNavigation = false }
    }
    success(targetGroupId ? t('ui.routingPolicySaved') : t('providers.migration.policyGroupCreatedde1b43'))
    if (unchanged) settingsOpen.value = false
    emit('saved')
    return unchanged
  } catch (err) {
    settingsOpen.value = true
    const status = (err as { response?: { status?: number } })?.response?.status
    saveConflict.value = Boolean(targetGroupId) && status === 409
    showError(saveConflict.value ? t('providers.migration.thisGroupWasUpdatedElsewherea29490') : parseApiError(err, targetGroupId ? t('providers.migration.failedToSaveSchedulingPolicyd47258') : t('providers.migration.failedToCreatePolicyGroup58a204')))
    log.error('保存调度策略失败:', err)
    return false
  } finally { saving.value = false }
}
async function ensureSaved(): Promise<boolean> {
  if (busy.value || !draft.value) return false
  if (!draftDirty.value) return !isNewDraft.value
  const approved = await confirm({ title: t('providers.migration.saveTheCurrentGroupFirstf30a4f'), message: t('providers.migration.thisGroupHasUnsavedChangesa09432'), confirmText: t('providers.migration.saveAndContinue4e2605'), cancelText: t('providers.migration.continueEditing3a481b'), variant: 'question' })
  return approved && await saveDraft()
}

async function confirmDeleteDraft(): Promise<void> {
  if (!draft.value?.id || busy.value) return
  const targetId = draft.value.id
  deleting.value = true
  try {
    await deleteRoutingGroup(targetId)
    groups.value = groups.value.filter(group => group.id !== targetId)
    clearDraft()
    internalNavigation = true
    try {
      await router.replace({ name: 'ProviderManagement', query: { ...route.query, view: undefined, group: defaultGroupId.value ?? undefined } })
      syncRouteState()
    } finally {
      internalNavigation = false
    }
    success(t('ui.routingPolicyDeleted'))
    emit('saved')
  } catch (err) {
    showError(parseApiError(err, t('providers.migration.failedToDeleteSchedulingPolicyba98ea')))
    log.error('删除调度策略失败:', err)
  } finally {
    deleting.value = false
  }
}

onMounted(() => {
  void refreshGroups()
  void loadGlobalModels({ cacheTtlMs: 60_000 })
  window.addEventListener('beforeunload', preventUnload)
})
onBeforeUnmount(() => window.removeEventListener('beforeunload', preventUnload))
watch(() => [route.name, route.query.group], syncRouteState)
watch(() => [draft.value, busy.value, activePolicy.value, providerModelIds.value], () => emit('context-change', { groupId: draft.value?.id ?? null, groupName: draft.value?.name ?? '', config: draft.value?.config_json ?? null, busy: busy.value, activePolicy: activePolicy.value, providerModelIds: providerModelIds.value, priorityMode, schedulingMode: schedulingMode.value }), { deep: true, immediate: true })
defineExpose({ updateDraftConfig, updatePriorityPolicy, refreshGroups, ensureSaved })

</script>

<style scoped>
.policy-header,
.policy-workspace,
.policy-actions {
  --policy-caption: light-dark(
    color-mix(in oklab, var(--foreground) 38%, var(--muted-foreground)),
    color-mix(in oklab, var(--muted-foreground) 86%, var(--background))
  );
  color: var(--foreground);
}

.policy-header h2 {
  color: var(--card-foreground);
}

.policy-header :deep([role='switch'][aria-checked='false']),
.policy-workspace :deep([role='switch'][aria-checked='false']) {
  background-color: var(--input);
}

.policy-workspace :deep(.text-muted-foreground),
.policy-header :deep(.text-muted-foreground) {
  color: var(--policy-caption);
}

.policy-workspace :deep(input),
.policy-workspace :deep(textarea) {
  background-color: transparent;
  border-color: color-mix(in oklab, var(--input) 45%, var(--border));
}

.policy-workspace :deep(input:focus-visible),
.policy-workspace :deep(textarea:focus-visible) {
  border-color: var(--ring);
  box-shadow: 0 0 0 3px color-mix(in oklab, var(--ring) 15%, transparent);
}

.policy-workspace :deep(button:focus-visible),
.policy-header :deep(button:focus-visible) {
  outline: 2px solid var(--ring);
  outline-offset: 2px;
}

.policy-workspace :deep(.text-destructive) {
  color: color-mix(in oklab, var(--color-error) 75%, var(--foreground));
}

.policy-workspace {
  display: grid;
  grid-template-columns: 9.75rem minmax(0, 1fr);
  grid-template-rows: minmax(0, 1fr);
  height: min(26rem, 100dvh - 13rem);
}

.policy-tabs {
  display: flex;
  flex-direction: column;
  gap: 0.375rem;
  padding: 1.25rem 0.75rem;
  border-right: 1px solid var(--border);
  background: var(--sidebar);
  overflow-y: auto;
}

.policy-tab {
  display: flex;
  align-items: center;
  gap: 0.625rem;
  padding: 0.625rem 0.75rem;
  border-radius: 0.5rem;
  color: var(--policy-caption);
  font-size: 0.875rem;
  font-weight: 500;
  text-align: left;
}

.policy-tab[aria-selected='false']:hover {
  background: var(--accent);
  color: var(--accent-foreground);
}

.policy-tab[aria-selected='true'] {
  color: var(--card-foreground);
  background: color-mix(in oklab, var(--foreground) 8%, var(--sidebar));
}

.policy-tab[aria-selected='true'] svg {
  color: var(--primary);
}

.policy-panel {
  min-width: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 1.5rem 1.75rem;
}

@media (width < 700px) {
  .policy-workspace {
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto minmax(0, 1fr);
    height: min(35rem, 100dvh - 13rem);
  }

  .policy-tabs {
    flex-direction: row;
    padding: 0.5rem 0.75rem;
    gap: 0.25rem;
    border-right: none;
    border-bottom: 1px solid var(--border);
  }

  .policy-tab {
    flex: 1;
    justify-content: center;
    padding: 0.5rem 0.25rem;
    font-size: 0.8125rem;
    text-align: center;
  }

  .policy-tab[aria-selected='true'] {
    box-shadow: inset 0 -2px var(--primary);
  }

  .policy-panel {
    padding: 1.25rem 1rem;
  }
}

@media (width < 640px) {
  .policy-workspace {
    height: min(35rem, 100dvh - 9rem);
  }
}

.group-navigation {
  box-shadow: inset 0 -1px var(--border);
}

.group-tab::after {
  content: '';
  position: absolute;
  inset: auto 0 0;
  height: 2px;
  border-radius: 2px 2px 0 0;
  background: var(--primary);
  transform: scaleX(0);
}

.group-tab[aria-selected='true']::after {
  transform: scaleX(1);
}

@media (prefers-reduced-motion: no-preference) {
  .group-tab::after {
    transition: transform 160ms ease-out;
  }
}
</style>

<template>
  <Popover v-model:open="open">
    <PopoverTrigger as-child>
      <Button
        type="button"
        variant="ghost"
        :size="showLabel ? 'sm' : 'icon'"
        :class="showLabel ? 'h-8 shrink-0 gap-1 px-2 text-xs font-medium' : 'h-7 w-7 shrink-0 text-muted-foreground'"
        :disabled="disabled"
        :aria-label="triggerLabel"
        :title="triggerLabel"
      >
        <Pencil class="h-3.5 w-3.5" />
        <template v-if="showLabel">
          {{ triggerLabel }}
        </template>
      </Button>
    </PopoverTrigger>
    <PopoverContent
      align="end"
      :side-offset="6"
      :collision-padding="12"
      class="z-[80] max-h-[var(--radix-popover-content-available-height)] w-[min(22rem,calc(100vw-1.5rem))] overflow-y-auto overscroll-contain p-0"
      :aria-label="t('ui.editApplicableModels')"
      @open-auto-focus.prevent="focusSearch"
    >
      <div class="flex items-center justify-between gap-2 px-3 pt-2 text-xs font-medium">
        <span>{{ t('ui.applicableModels') }}</span>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          class="h-7 w-7 text-muted-foreground"
          :aria-label="t('ui.closeModelSelection')"
          @click="open = false"
        >
          <X class="h-3.5 w-3.5" />
        </Button>
      </div>
      <RoutingModelSelector
        ref="selector"
        inline
        compact
        narrow
        :model-value="modelValue"
        :models="models"
        :assigned-models="assignedModels"
        :loading="loading"
        :error="error"
        :disabled="disabled"
        @update:model-value="emit('update:modelValue', $event)"
        @reload="emit('reload')"
        @close="open = false"
      />
      <div class="sticky bottom-0 flex items-center justify-end gap-2 border-t border-border bg-background px-3 py-2">
        <span
          v-if="showLabel"
          class="mr-auto text-xs text-muted-foreground"
          aria-live="polite"
        >{{ t('routing.selectedModelCount', { count: modelValue.length }) }}</span>
        <Button
          type="button"
          :variant="showLabel ? 'default' : 'ghost'"
          size="sm"
          class="h-7 px-2 text-xs"
          :aria-label="t('ui.finishSelection')"
          @click="open = false"
        >
          {{ t('ui.completed') }}
        </Button>
      </div>
    </PopoverContent>
  </Popover>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'

import { computed, nextTick, ref, watch } from 'vue'
import { Pencil, X } from 'lucide-vue-next'
import { Button, Popover, PopoverContent, PopoverTrigger } from '@/components/ui'
import type { GlobalModelResponse } from '@/api/global-models'
import RoutingModelSelector from './RoutingModelSelector.vue'

const props = defineProps<{
  modelValue: string[]
  models: GlobalModelResponse[]
  assignedModels: Record<string, number>
  loading?: boolean
  error?: string | null
  disabled?: boolean
  open: boolean
  showLabel?: boolean
}>()

const emit = defineEmits<{
  'update:modelValue': [models: string[]]
  reload: []
  'update:open': [open: boolean]
}>()

const { t } = useI18n()
const triggerLabel = computed(() => props.showLabel && !props.modelValue.length ? t('ui.selectModel') : t('ui.editModel'))

const open = computed({
  get: () => props.open,
  set: value => emit('update:open', value),
})
const selector = ref<InstanceType<typeof RoutingModelSelector> | null>(null)

watch(() => props.disabled, disabled => { if (disabled) open.value = false })

async function focusSearch(): Promise<void> {
  await nextTick()
  selector.value?.focusSearch()
}

</script>

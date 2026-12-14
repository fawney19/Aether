<template>
  <EmptyState
    v-if="loadFailed"
    class="min-h-80 flex-1 px-5"
    type="error"
    :title="t('ui.failedToLoadProviderList')"
    description=""
    :action-text="t('ui.reload')"
    action-variant="outline"
    action-size="sm"
    @action="$emit('retry')"
  />
  <EmptyState
    v-else-if="hasActiveFilters"
    class="min-h-80 flex-1 px-5"
    type="filter"
    :title="t('ui.noMatchingProviders')"
    :description="t('ui.tryAdjustingFilters')"
    :action-text="t('ui.clearFilters')"
    action-variant="outline"
    action-size="sm"
    @action="$emit('resetFilters')"
  />
  <div
    v-else
    class="flex min-h-80 flex-1 flex-col items-center justify-center px-6 py-12 text-center sm:min-h-96"
  >
    <div
      class="provider-illustration relative isolate mb-5 flex h-24 w-full items-center justify-center gap-2"
      aria-hidden="true"
    >
      <span class="mt-3 grid h-14 w-14 -rotate-12 place-items-center rounded-2xl border border-border shadow-sm">
        <img
          src="/claude-color.svg"
          class="h-7 w-7"
          alt=""
        >
      </span>
      <span class="grid h-[4.25rem] w-[4.25rem] place-items-center rounded-2xl border border-border shadow-md">
        <img
          src="/openai.svg"
          class="h-9 w-9 dark:invert"
          alt=""
        >
      </span>
      <span class="mt-3 grid h-14 w-14 rotate-12 place-items-center rounded-2xl border border-border shadow-sm">
        <img
          src="/gemini-color.svg"
          class="h-7 w-7"
          alt=""
        >
      </span>
    </div>
    <h4 class="text-lg font-semibold text-foreground">
      {{ t('ui.noProvidersYet') }}
    </h4>
    <p class="mt-2 max-w-sm text-sm leading-relaxed text-muted-foreground">
      {{ t('ui.providerSetupHint') }}
    </p>
    <Button
      class="mt-6 h-10 gap-2 px-4"
      @click="$emit('addProvider')"
    >
      <Plus class="h-4 w-4" />
      {{ t('ui.addProvider') }}
    </Button>
  </div>
</template>

<script setup lang="ts">
import { Plus } from 'lucide-vue-next'
import EmptyState from '@/components/common/EmptyState.vue'
import Button from '@/components/ui/button.vue'
import { useI18n } from '@/i18n'

defineProps<{
  hasActiveFilters: boolean
  loadFailed: boolean
}>()

defineEmits<{
  resetFilters: []
  addProvider: []
  retry: []
}>()

const { t } = useI18n()
</script>

<style scoped>
.provider-illustration::before {
  content: '';
  position: absolute;
  z-index: -1;
  inset: -2rem 0;
  background: radial-gradient(var(--border) 1px, transparent 1px) center / 12px 12px;
  mask-image: radial-gradient(ellipse 12rem 5rem, transparent 50%, black 68%, transparent);
}
</style>

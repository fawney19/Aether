<template>
  <DefineQuotaDetails>
    <div :class="[mobile ? '' : 'w-full max-w-[208px]', { 'space-y-2': !numericOnly }]">
      <div
        data-testid="pool-quota-rows"
        :class="numericOnly ? 'grid grid-cols-2 gap-x-3 gap-y-1.5 min-w-0' : 'space-y-2'"
      >
        <div
          v-for="(item, index) in items"
          :key="`${item.label}-${index}`"
          :class="item.numericOnly
            ? 'flex min-w-0 items-baseline justify-between gap-2 text-[10px] leading-4'
            : mobile
              ? 'flex flex-col gap-1 min-w-0'
              : 'flex flex-col gap-1 min-w-[140px] max-w-[208px]'"
        >
          <div :class="item.numericOnly ? 'contents' : 'flex items-center justify-between text-[10px] leading-none'">
            <span
              data-testid="pool-quota-period-label"
              :class="item.numericOnly
                ? 'min-w-0 truncate text-muted-foreground'
                : 'text-muted-foreground font-medium shrink-0'"
              :title="item.numericOnly ? item.label : undefined"
            >{{ item.label }}</span>
            <span
              v-if="item.resetText && !item.numericOnly"
              data-testid="pool-quota-reset-text"
              class="text-muted-foreground/80 tabular-nums truncate"
              :title="item.resetText"
            >{{ item.resetText }}</span>
          </div>
          <div :class="item.numericOnly ? 'contents' : 'flex items-center gap-1.5'">
            <div
              v-if="!item.numericOnly"
              data-testid="pool-quota-progress-track"
              class="relative flex-1 h-1.5 rounded-full bg-border overflow-hidden"
            >
              <div
                class="absolute left-0 top-0 h-full rounded-full transition-all duration-300"
                :class="item.barClass"
                :style="{ width: `${item.remainingPercent}%` }"
              />
            </div>
            <span
              data-testid="pool-quota-meter-text"
              class="shrink-0 text-[10px] font-medium tabular-nums leading-none"
              :class="[{ 'text-right': item.numericOnly }, item.meterClass]"
            >{{ item.meterText }}</span>
          </div>
        </div>
      </div>
      <div
        v-if="accountQuotaText"
        class="text-[10px] leading-none text-muted-foreground tabular-nums"
      >
        {{ accountQuotaText }}
      </div>
      <div
        v-if="resetCreditText"
        data-testid="pool-quota-reset-credits"
        class="mt-2 border-t border-border/50 pt-1.5 text-[10px] leading-4 text-muted-foreground"
      >
        <div class="flex flex-wrap items-center gap-x-1">
          <button
            v-if="canConsumeResetCredit"
            type="button"
            :disabled="consumingResetCredit"
            class="font-medium text-primary hover:underline disabled:pointer-events-none disabled:opacity-60"
            @click="emit('consume-reset-credit')"
          >
            {{ consumingResetCredit ? t('ui.resetting') : t('ui.clickToReset') }}
          </button>
          <span>{{ resetCreditText }}</span>
        </div>
        <div
          v-if="resetCreditItems.length"
          class="truncate tabular-nums"
          :title="resetDetails"
        >
          {{ resetDetails }}
        </div>
      </div>
    </div>
  </DefineQuotaDetails>

  <div
    v-if="mobile"
    class="rounded-xl border border-border/50 bg-muted/30 px-3 py-2 text-xs"
  >
    <div class="text-muted-foreground mb-1">
      {{ t('ui.quotae284fc9') }}
    </div>
    <QuotaDetails v-if="items.length" />
    <div
      v-else
      :class="fallback ? textClass : 'text-muted-foreground'"
    >
      {{ fallback || '-' }}
    </div>
  </div>
  <QuotaDetails v-else-if="items.length" />
  <span
    v-else
    :class="fallback ? textClass : 'text-xs text-muted-foreground'"
  >{{ fallback || '-' }}</span>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { createReusableTemplate } from '@vueuse/core'
import { useI18n } from '@/i18n'

export interface PoolQuotaProgressDisplayItem {
  label: string
  remainingPercent: number
  resetText: string
  meterText: string
  barClass: string
  meterClass: string
  numericOnly?: boolean
}

const props = withDefaults(defineProps<{
  items: PoolQuotaProgressDisplayItem[]
  accountQuotaText?: string | null
  fallbackText?: string | null
  textClass?: string
  variant?: 'desktop' | 'mobile'
  resetCreditText?: string | null
  resetCreditItems?: string[]
  canConsumeResetCredit?: boolean
  consumingResetCredit?: boolean
}>(), {
  accountQuotaText: null,
  fallbackText: null,
  textClass: '',
  variant: 'desktop',
  resetCreditText: null,
  resetCreditItems: () => [],
  canConsumeResetCredit: false,
  consumingResetCredit: false,
})

const emit = defineEmits<{
  'consume-reset-credit': []
}>()

const { t } = useI18n()
const [DefineQuotaDetails, QuotaDetails] = createReusableTemplate()
const mobile = computed(() => props.variant === 'mobile')
const numericOnly = computed(() => props.items.every(item => item.numericOnly))
const fallback = computed(() => props.accountQuotaText || props.fallbackText)
const resetDetails = computed(() => props.resetCreditItems.join(' · '))
</script>

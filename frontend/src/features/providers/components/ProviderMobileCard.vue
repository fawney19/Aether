<template>
  <div
    class="provider-card grid min-w-0 items-center gap-x-3 gap-y-2.5 px-4 py-4 hover:bg-muted/20 transition-colors cursor-pointer"
    @click="$emit('viewDetail', provider.id)"
  >
    <div class="provider-identity flex min-w-0 items-center gap-2">
      <slot name="drag-handle" />
      <div class="flex-1 min-w-0 space-y-0.5">
        <div class="flex items-center gap-1.5">
          <span
            class="truncate text-sm font-semibold text-foreground"
            :title="provider.name"
          >{{ provider.name }}</span>
          <a
            v-if="safeProviderWebsite"
            :href="safeProviderWebsite"
            target="_blank"
            rel="noopener noreferrer"
            class="text-muted-foreground hover:text-primary transition-colors shrink-0"
            :title="safeProviderWebsite"
            @click.stop
          >
            <ExternalLink class="w-3.5 h-3.5" />
          </a>
          <Badge
            :variant="provider.is_active ? 'success' : 'secondary'"
            class="shrink-0 whitespace-nowrap text-xs"
          >
            {{ provider.is_active ? t('ui.enableGlobally') : t('ui.disableGlobally') }}
          </Badge>
        </div>
        <!-- 内联编辑备注 (移动端) -->
        <div
          v-if="editingDescriptionId === provider.id"
          data-desc-editor
          class="flex items-center gap-1 max-w-[180px]"
          @click.stop
        >
          <input
            v-model="localDescriptionValue"
            v-auto-focus
            class="flex-1 min-w-0 text-xs px-1.5 py-0.5 rounded border border-border bg-background text-foreground focus:outline-none focus:ring-1 focus:ring-primary/50"
            :placeholder="t('ui.enterNotes')"
            @keydown="handleDescriptionKeydown"
          >
          <button
            class="shrink-0 p-0.5 rounded hover:bg-muted text-primary"
            :title="t('ui.save')"
            @click="handleSave"
          >
            <Check class="w-3.5 h-3.5" />
          </button>
          <button
            class="shrink-0 p-0.5 rounded hover:bg-muted text-muted-foreground"
            :title="t('common.cancel')"
            @click="handleCancel"
          >
            <X class="w-3.5 h-3.5" />
          </button>
        </div>
        <span
          v-else-if="provider.description"
          class="text-xs text-muted-foreground truncate block max-w-[120px] group/desc cursor-pointer hover:text-foreground/70 transition-colors"
          :title="provider.description"
          @click="handleStartEdit"
        >{{ provider.description }} <Pencil class="w-3 h-3 inline-block opacity-0 group-hover/desc:opacity-50 transition-opacity" /></span>
        <span
          v-else
          class="text-xs text-muted-foreground cursor-pointer hover:text-foreground/70 transition-colors"
          @click="handleStartEdit"
        >{{ t('ui.addNotes') }}</span>
      </div>
    </div>
    <div class="provider-scheduling min-w-0">
      <slot name="scheduling" />
    </div>
    <div
      class="provider-actions flex items-center gap-0.5 text-muted-foreground"
      @click.stop
    >
      <slot name="group-action" />
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :title="t('ui.viewDetails')"
        @click="$emit('viewDetail', provider.id)"
      >
        <Eye class="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :title="t('ui.editProvider')"
        @click="$emit('editProvider', provider)"
      >
        <Edit class="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :title="t('ui.opsConfiguration')"
        @click="$emit('openOpsConfig', provider)"
      >
        <KeyRound class="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :title="provider.is_active ? t('ui.disableProviderGlobally') : t('ui.enableProviderGlobally')"
        :aria-label="provider.is_active ? t('ui.disableProviderGlobally') : t('ui.enableProviderGlobally')"
        @click="$emit('toggleStatus', provider)"
      >
        <Power class="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :title="t('ui.deleteProvider')"
        @click="$emit('deleteProvider', provider)"
      >
        <Trash2 class="h-3.5 w-3.5" />
      </Button>
    </div>

    <!-- 计费类型、余额和资源统计 -->
    <div class="provider-resources flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs">
      <Badge
        variant="outline"
        class="text-xs font-normal border-border/50"
      >
        {{ formatBillingType(provider.billing_type || 'pay_as_you_go') }}
      </Badge>
      <!-- 余额加载中 -->
      <span
        v-if="provider.ops_configured && isBalanceLoading(provider.id)"
        class="text-muted-foreground flex items-center gap-1"
      >
        <Loader2 class="h-3 w-3 animate-spin" />
        {{ t('common.loading') }}
      </span>
      <!-- 余额（从上游 API 查询） -->
      <span
        v-else-if="provider.ops_configured && getProviderBalance(provider.id)"
        class="text-muted-foreground"
      >
        {{ t('ui.balance') }} <span class="font-semibold text-foreground/90">{{ formatBalanceDisplay(getProviderBalance(provider.id)) }}</span>
        <!-- Cookie 失效警告 -->
        <span
          v-if="getProviderCookieExpired(provider.id)"
          class="ml-1 text-amber-600 dark:text-amber-500"
          :title="getProviderCookieExpired(provider.id)?.message"
        >{{ t('ui.checkInCookieExpired') }}</span>
        <!-- 签到状态显示 -->
        <span
          v-else-if="getProviderCheckin(provider.id) && getProviderCheckin(provider.id)?.success !== false"
          class="ml-1 text-muted-foreground"
          :title="getProviderCheckin(provider.id)?.message"
        >{{ t('ui.checkedIn') }}</span>
        <span
          v-else-if="getProviderCheckin(provider.id)?.success === false"
          class="ml-1 text-destructive/70"
          :title="getProviderCheckin(provider.id)?.message"
        >{{ t('ui.checkInFailed') }}</span>
      </span>
      <!-- 余额查询失败时显示错误 -->
      <span
        v-else-if="provider.ops_configured && getProviderBalanceError(provider.id)"
        class="text-destructive/80"
        :title="getProviderBalanceError(provider.id)?.message"
      >
        {{ getProviderBalanceError(provider.id)?.message }}
      </span>
      <!-- 本地配额 -->
      <span
        v-else-if="provider.billing_type === 'monthly_quota'"
        class="text-muted-foreground"
      >
        {{ t('ui.quotae284fc9') }} <span
          class="font-semibold"
          :class="getQuotaUsedColorClass(provider)"
        >${{ (provider.monthly_used_usd ?? 0).toFixed(2) }}</span>/<span class="font-medium">${{ (provider.monthly_quota_usd ?? 0).toFixed(2) }}</span>
      </span>
      <span class="text-muted-foreground">
        {{ t('ui.endpoint52fff16') }} {{ provider.active_endpoints }}/{{ provider.total_endpoints }}
      </span>
      <span class="text-muted-foreground">
        {{ getCredentialLabel(provider) }} {{ provider.active_keys }}/{{ provider.total_keys }}
      </span>
      <span class="text-muted-foreground">
        {{ t('ui.model') }} {{ provider.active_models }}/{{ provider.total_models }}
      </span>
    </div>

    <!-- 端点健康 -->
    <div
      v-if="provider.endpoint_health_details && provider.endpoint_health_details.length > 0"
      class="provider-health grid w-full max-w-[240px] grid-cols-3 gap-x-3 gap-y-2"
    >
      <div
        v-for="endpoint in sortEndpoints(provider.endpoint_health_details)"
        :key="endpoint.api_format"
        class="flex flex-col gap-1.5"
        :title="getEndpointTooltip(endpoint, locale)"
      >
        <!-- 上排：缩写 + 百分比 -->
        <div class="flex items-center justify-between text-[10px] leading-none">
          <span class="font-medium text-muted-foreground/80">
            {{ formatApiFormatShort(endpoint.api_format) }}
          </span>
          <span class="font-medium text-muted-foreground/80">
            {{ getEndpointHealthLabel(endpoint) }}
          </span>
        </div>

        <!-- 下排：进度条 -->
        <div class="h-1.5 w-full bg-border dark:bg-border/80 rounded-full overflow-hidden">
          <div
            class="h-full rounded-full transition-all duration-300"
            :class="getEndpointDotColor(endpoint)"
            :style="{ width: getEndpointHealthBarWidth(endpoint) }"
          />
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  Edit,
  Eye,
  Trash2,
  Power,
  KeyRound,
  ExternalLink,
  Pencil,
  Check,
  X,
  Loader2,
} from 'lucide-vue-next'
import Button from '@/components/ui/button.vue'
import Badge from '@/components/ui/badge.vue'
import { type ProviderWithEndpointsSummary, formatApiFormatShort } from '@/api/endpoints'
import { formatBillingType } from '@/utils/format'
import {
  sortEndpoints,
  getEndpointHealthLabel,
  getEndpointHealthBarWidth,
  getEndpointDotColor,
  getEndpointTooltip,
} from '@/features/providers/composables/useEndpointStatus'
import { isKeyManagedProviderType } from '../utils/providerTypeUtils'
import { useI18n } from '@/i18n'
import { safeExternalWebUrl } from '@/utils/navigationSecurity'

const props = defineProps<{
  provider: ProviderWithEndpointsSummary
  editingDescriptionId: string | null
  // Balance functions
  isBalanceLoading: (providerId: string) => boolean
  getProviderBalance: (providerId: string) => { available: number | null; currency: string } | null
  getProviderBalanceError: (providerId: string) => { status: string; message: string } | null
  getProviderCheckin: (providerId: string) => { success: boolean | null; message: string } | null
  getProviderCookieExpired: (providerId: string) => { expired: boolean; message: string } | null
  formatBalanceDisplay: (balance: { available: number | null; currency: string } | null) => string
  getQuotaUsedColorClass: (provider: ProviderWithEndpointsSummary) => string
}>()

const emit = defineEmits<{
  'viewDetail': [providerId: string]
  'editProvider': [provider: ProviderWithEndpointsSummary]
  'openOpsConfig': [provider: ProviderWithEndpointsSummary]
  'toggleStatus': [provider: ProviderWithEndpointsSummary]
  'deleteProvider': [provider: ProviderWithEndpointsSummary]
  'startEditDescription': [event: Event, provider: ProviderWithEndpointsSummary]
  'saveDescription': [event: Event, provider: ProviderWithEndpointsSummary, value: string]
  'cancelEditDescription': [event?: Event]
}>()

const { t, locale } = useI18n()

const vAutoFocus = {
  mounted: (el: HTMLElement) => el.focus(),
}

const localDescriptionValue = ref('')

const safeProviderWebsite = computed(() => safeExternalWebUrl(props.provider.website))

watch(
  () => props.editingDescriptionId,
  (newId) => {
    if (newId === props.provider.id) {
      localDescriptionValue.value = props.provider.description || ''
    }
  },
)

function handleStartEdit(event: Event) {
  event.stopPropagation()
  emit('startEditDescription', event, props.provider)
}

function handleSave(event: Event) {
  event.stopPropagation()
  emit('saveDescription', event, props.provider, localDescriptionValue.value)
}

function handleCancel(event?: Event) {
  event?.stopPropagation()
  emit('cancelEditDescription', event)
}

function handleDescriptionKeydown(event: KeyboardEvent) {
  if (event.key === 'Enter') {
    event.preventDefault()
    handleSave(event)
  } else if (event.key === 'Escape') {
    handleCancel(event)
  }
}

function getCredentialLabel(provider: ProviderWithEndpointsSummary): string {
  return isKeyManagedProviderType(provider.provider_type) ? t('ui.key') : t('ui.account')
}
</script>

<style scoped>
.provider-card {
  grid-template-columns: minmax(0, 1fr);
}

@container provider-directory (min-width: 32rem) {
  .provider-card {
    grid-template-columns: minmax(0, 1fr) auto;
    padding-inline: 1.25rem;
  }

  .provider-identity, .provider-resources, .provider-health {
    grid-column: 1;
  }

  .provider-actions, .provider-scheduling {
    grid-column: 2;
    justify-self: end;
  }

  .provider-actions {
    grid-row: 1;
  }

  .provider-scheduling {
    grid-row: 2;
  }
}
</style>

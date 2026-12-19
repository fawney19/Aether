<template>
  <Dialog
    v-if="pending || failure"
    :model-value="true"
    :title="provider.name"
    size="sm"
    @update:model-value="close"
  >
    <p
      v-if="failure"
      role="alert"
      class="text-sm text-destructive"
    >
      {{ failure }}
    </p>
    <p
      v-else
      role="status"
      class="flex items-center gap-2 text-sm text-muted-foreground"
    >
      <Loader2 class="size-4 animate-spin" />
      {{ t('common.loading') }}
    </p>
    <template #footer>
      <Button
        variant="outline"
        @click="close"
      >
        {{ t('common.cancel') }}
      </Button>
      <Button
        v-if="failure"
        @click="prepare"
      >
        {{ locale === 'zh-CN' ? '重试' : 'Retry' }}
      </Button>
    </template>
  </Dialog>
  <EndpointFormDialog
    v-else-if="step === 'endpoints'"
    :model-value="true"
    :provider="provider"
    :endpoints="endpoints"
    :system-format-conversion-enabled="conversion"
    :provider-format-conversion-enabled="provider.enable_format_conversion"
    @update:model-value="onOpen"
    @endpoint-created="endpointsChanged"
    @endpoint-updated="endpointsChanged"
  />
  <BatchAssignModelsDialog
    v-else-if="step === 'models'"
    :open="true"
    :provider-id="provider.id"
    :provider-name="provider.name"
    @update:open="onOpen"
    @changed="changed"
  />
  <OAuthAccountDialog
    v-else-if="account"
    :open="true"
    :provider-id="provider.id"
    :provider-type="provider.provider_type ?? null"
    @close="close"
    @saved="changed"
  />
  <KeyFormDialog
    v-else
    :open="true"
    :endpoint="endpoints[0] ?? null"
    :editing-key="null"
    :provider-id="provider.id"
    :provider-plugin-id="provider.provider_plugin_id"
    :provider-type="provider.provider_type ?? null"
    :available-api-formats="formats"
    @close="close"
    @saved="changed"
  />
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { Loader2 } from 'lucide-vue-next'
import { Dialog, Button } from '@/components/ui'
import { useI18n } from '@/i18n'
import { useToast } from '@/composables/useToast'
import { parseApiError } from '@/utils/errorParser'
import { adminApi } from '@/api/admin'
import { getProviderEndpoints, type ProviderEndpoint, type ProviderWithEndpointsSummary } from '@/api/endpoints'
import { compareApiFormats, sortApiFormats } from '@/api/endpoints/types/apiFormat'
import { isOAuthAccountProviderType } from '../utils/providerTypeUtils'
import type { SetupStep } from '../utils/providerReadiness'
import EndpointFormDialog from './EndpointFormDialog.vue'
import KeyFormDialog from './KeyFormDialog.vue'
import OAuthAccountDialog from './OAuthAccountDialog.vue'
import BatchAssignModelsDialog from './BatchAssignModelsDialog.vue'

const props = defineProps<{ provider: ProviderWithEndpointsSummary; step: SetupStep }>()
const emit = defineEmits<{ close: []; changed: [providerId: string] }>()
const { t, locale } = useI18n()
const { error } = useToast()
const account = computed(() => isOAuthAccountProviderType(props.provider.provider_type))
const endpoints = ref<ProviderEndpoint[]>([])
const formats = computed(() => sortApiFormats([...new Set(
  [...(props.provider.api_formats ?? []), ...endpoints.value.map(endpoint => endpoint.api_format)].filter(Boolean),
)]))
const pending = ref(props.step !== 'models')
const failure = ref('')
const conversion = ref(false)
let revision = 0
const close = () => emit('close')
function onOpen(open: boolean) { if (!open) close() }
function changed() { emit('changed', props.provider.id) }

async function readEndpoints() {
  const rows = await getProviderEndpoints(props.provider.id)
  return rows.sort((a, b) => compareApiFormats(a.api_format, b.api_format))
}

async function prepare() {
  if (props.step === 'models') return
  pending.value = true
  failure.value = ''
  const request = ++revision
  try {
    const [rows, enabled] = await Promise.all([
      readEndpoints(),
      props.step === 'endpoints'
        ? adminApi.getSystemConfig('enable_format_conversion').then(r => r.value === true).catch(() => false)
        : false,
    ])
    if (request !== revision) return
    endpoints.value = rows
    conversion.value = enabled
    if (props.step === 'credentials' && !rows.length) {
      failure.value = t('ui.addAnEndpointBeforeAddingKeys')
      changed()
    }
  } catch (err) {
    if (request === revision) failure.value = parseApiError(err, t('ui.failedToLoadEndpoints'))
  } finally {
    if (request === revision) pending.value = false
  }
}

async function endpointsChanged() {
  const request = ++revision
  changed()
  try {
    const rows = await readEndpoints()
    if (request === revision) endpoints.value = rows
  } catch (err) {
    if (request === revision) error(parseApiError(err, t('ui.failedToLoadEndpoints')))
  }
}
onMounted(prepare)
onBeforeUnmount(() => { revision++ })
</script>

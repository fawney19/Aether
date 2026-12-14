<template>
  <Label for="provider-type">{{ t('ui.providerType1103e74') }}</Label>
  <Select
    :model-value="selectedValue"
    :disabled="!!fixedType && fixedType !== 'custom' && fixedType !== 'codex'"
    @update:model-value="selectType"
    @update:open="open => open && loadPlugins()"
  >
    <SelectTrigger
      id="provider-type"
      :title="selectedLabel"
    >
      <SelectValue>{{ selectedLabel }}</SelectValue>
    </SelectTrigger>
    <SelectContent :search-threshold="1">
      <div
        role="group"
        :aria-label="t('plugins.builtinProviderTypes')"
        class="option-group"
      >
        <p class="px-3 py-1 text-xs font-medium text-muted-foreground">
          {{ t('plugins.builtinProviderTypes') }}
        </p>
        <SelectItem
          v-for="type in builtinTypes"
          :key="type"
          :value="type"
          :text-value="builtinLabels[type]"
        >
          {{ builtinLabels[type] }}
        </SelectItem>
      </div>
      <div
        v-if="pluginOptions.length || showMissingBinding || loading || loadError"
        role="group"
        :aria-label="t('plugins.installed')"
        class="option-group mt-1 border-t border-border pt-1"
      >
        <p class="px-3 py-1 text-xs font-medium text-muted-foreground">
          {{ t('plugins.installed') }}
        </p>
        <p
          v-if="loadError"
          role="status"
          class="px-3 py-1 text-xs text-muted-foreground"
          :title="loadError"
        >
          {{ t('plugins.providerTypesLoadError') }}
        </p>
        <p
          v-else-if="loading && !pluginOptions.length"
          role="status"
          class="px-3 py-1 text-xs text-muted-foreground"
        >
          {{ t('plugins.loading') }}
        </p>
        <SelectItem
          v-if="showMissingBinding"
          :value="selectedValue"
          disabled
        >
          {{ selectedLabel }}
        </SelectItem>
        <SelectItem
          v-for="option in pluginOptions"
          :key="option.id"
          :value="'plugin:' + option.id"
          :disabled="!option.active || loading || !!loadError"
          :text-value="option.label"
        >
          {{ option.label }}
        </SelectItem>
      </div>
    </SelectContent>
  </Select>
  <p
    v-if="needsPluginCenter"
    class="text-xs text-muted-foreground"
  >
    <a
      class="underline underline-offset-2 hover:text-foreground"
      href="/admin/provider-plugins"
      target="_blank"
      rel="noopener noreferrer"
    >
      {{ t(hasInactiveOption ? 'plugins.activateInCenter' : 'plugins.openCenter') }}
    </a>
  </p>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Label } from '@/components/ui'
import { useI18n } from '@/i18n'
import type { ProviderType } from '@/api/endpoints/types'
import { listProviderPlugins, type InstalledPluginVersion, type ProviderPlugin } from '@/api/providerPlugins'
import { parseApiError } from '@/utils/errorParser'

const props = defineProps<{ fixedType?: ProviderType }>()
const providerType = defineModel<ProviderType>('providerType', { required: true })
const pluginId = defineModel<string>('pluginId', { required: true })
const { t } = useI18n()
const plugins = ref<ProviderPlugin[]>([])
const loading = ref(false)
const loadError = ref('')
const builtinLabels = computed(() => ({
  custom: t('ui.custom4eafa9e'),
  vertex_ai: 'Vertex AI',
  claude_code: t('ui.claudeCodeExperimentalFeature'),
  codex: 'Codex',
  chatgpt_web: 'ChatGPT Web',
  gemini_cli: 'Gemini CLI',
  grok: 'Grok',
  xai: 'xAI',
  kiro: 'Kiro',
  windsurf: 'Windsurf',
  antigravity: 'Antigravity',
}) satisfies Record<ProviderType, string>)
const builtinTypes = computed(() => props.fixedType ? [props.fixedType] : Object.keys(builtinLabels.value) as ProviderType[])

function pluginProviderType(id: string, release: InstalledPluginVersion): ProviderType | undefined {
  const supportsResponses = release.formats.includes('openai:responses')
  if (release.kind == null && release.provider_type == null) {
    return id === 'codex' && supportsResponses ? 'codex' : 'custom'
  }
  if (release.kind !== 'provider') return
  const profile = release.provider_type === 'codex' ? 'codex_oauth' : 'api_key'
  if (release.auth && release.auth.profile !== profile) return
  const caps = release.capabilities
  if (caps && (!caps.stream || caps.websocket || caps.model_discovery || caps.quota_query)) return
  if (release.provider_type === 'custom' || (release.provider_type === 'codex' && supportsResponses)) {
    return release.provider_type
  }
}

function pluginLabel(id: string, release: InstalledPluginVersion | undefined, state?: string) {
  const details = [release?.author, release?.version, state].filter(Boolean).join(' · ')
  return t('plugins.providerOption', { name: release?.name || id, details })
}

const pluginOptions = computed(() => plugins.value.flatMap(plugin => {
  const active = plugin.versions.find(v => v.version === plugin.active_version)
  // The active version defines the provider's configuration and receives its requests.
  // For inactive plugins show an installed version compatible with the current form.
  const release = active ?? plugin.versions.find(v => {
    const type = pluginProviderType(plugin.id, v)
    return type && (!props.fixedType || type === props.fixedType)
  })
  if (!release) return []
  const type = pluginProviderType(plugin.id, release)
  if (!type || (props.fixedType && type !== props.fixedType)) return []
  const label = pluginLabel(plugin.id, release, active ? undefined : t('plugins.inactive'))
  return [{ id: plugin.id, type, active: !!active, label }]
}))
const selectedValue = computed(() => pluginId.value ? `plugin:${pluginId.value}` : providerType.value)
const selectedOption = computed(() => pluginOptions.value.find(option => option.id === pluginId.value))
const showMissingBinding = computed(() => !!pluginId.value && !selectedOption.value)
const selectedLabel = computed(() => {
  if (!pluginId.value) return builtinLabels.value[providerType.value] ?? providerType.value
  if (selectedOption.value) return selectedOption.value.label
  const plugin = plugins.value.find(p => p.id === pluginId.value)
  const release = plugin?.versions.find(v => v.version === plugin.active_version) ?? plugin?.versions[0]
  if (release || loadError.value) return pluginLabel(pluginId.value, release, t('plugins.existingBinding'))
  return loading.value ? pluginId.value : pluginLabel(pluginId.value, undefined, t('plugins.bindingUnavailable'))
})
const hasInactiveOption = computed(() => pluginOptions.value.some(option => !option.active))
const needsPluginCenter = computed(() => hasInactiveOption.value || (!loading.value && showMissingBinding.value))

function selectType(value: string) {
  if (value.startsWith('plugin:')) {
    const option = pluginOptions.value.find(item => `plugin:${item.id}` === value)
    if (option?.active && !loading.value && !loadError.value) {
      providerType.value = option.type
      pluginId.value = option.id
    }
  } else if (builtinTypes.value.includes(value as ProviderType)) {
    providerType.value = value as ProviderType
    pluginId.value = ''
  }
}

async function loadPlugins() {
  if (loading.value) return
  loading.value = true
  try {
    plugins.value = await listProviderPlugins()
    loadError.value = ''
  } catch (err) {
    loadError.value = parseApiError(err, t('plugins.providerTypesLoadError'))
  } finally {
    loading.value = false
  }
}

watch(pluginId, id => {
  if (id && !plugins.value.some(plugin => plugin.id === id)) void loadPlugins()
}, { immediate: true })
</script>

<style scoped>
/* Search hides unmatched options. Keep each heading with its visible options. */
.option-group:not(:has([role="option"]:not(.hidden), [role="status"])) {
  display: none;
}
</style>

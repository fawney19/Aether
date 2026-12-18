<template>
  <div class="space-y-4">
    <div
      role="group"
      :aria-label="t('plugins.catalogSource')"
      class="mb-7 flex items-center gap-1.5"
    >
      <button
        v-for="scope in scopes"
        :key="scope"
        type="button"
        class="rounded-full px-3.5 py-1.5 text-sm font-medium transition-colors focus-visible:outline-ring"
        :class="selectedScope === scope ? 'bg-muted text-foreground' : 'text-muted-foreground hover:bg-muted/50 hover:text-foreground'"
        :aria-pressed="selectedScope === scope"
        @click="selectedScope = scope"
      >
        {{ t(scope === 'official' ? 'plugins.officialCatalog' : 'plugins.customCatalog') }}
      </button>
    </div>
    <ul
      v-if="selectedScope === 'custom' && warnings.length && !loading && !catalogError"
      aria-live="polite"
      class="space-y-1 rounded-lg border border-border p-3 text-sm text-muted-foreground"
    >
      <li
        v-for="warning in warnings"
        :key="warning"
      >
        {{ warning }}
      </li>
    </ul>
    <p
      v-if="selectedScope === 'official' && officialStatus === 'partial' && directoryEntries.length && !loading && !catalogError"
      role="status"
      class="rounded-lg border border-border p-3 text-sm text-muted-foreground"
    >
      {{ t('plugins.partialOfficialCatalog') }}
    </p>
    <p
      v-if="loading"
      role="status"
      class="flex items-center justify-center gap-2 py-12 text-sm text-muted-foreground"
    >
      <LoaderCircle class="h-4 w-4 animate-spin" />{{ t('plugins.loading') }}
    </p>
    <div
      v-else-if="!catalogError && !directoryEntries.length"
      role="status"
      class="py-16 text-center text-muted-foreground"
    >
      <Search
        v-if="scopedItems.length"
        class="mx-auto mb-4 h-12 w-12 text-muted-foreground/50"
      />
      <PackageOpen
        v-else
        class="mx-auto mb-4 h-12 w-12 text-muted-foreground/50"
      />
      <p>
        {{ emptyMessage }}
      </p>
    </div>
    <ul
      v-else-if="!catalogError"
      class="grid items-start gap-x-10 gap-y-1 md:grid-cols-2"
    >
      <li
        v-for="({ release, icon, label }, index) in directoryEntries"
        :key="sourceKey(release)"
        class="min-w-0"
      >
        <button
          type="button"
          aria-haspopup="dialog"
          :aria-label="release.name || release.id"
          :aria-describedby="rowId + index"
          class="flex min-h-[4.25rem] w-full items-center gap-3 rounded-xl px-2 py-2 text-left hover:bg-muted/40 focus-visible:outline-ring"
          @click="emit('details', release)"
        >
          <span
            class="grid h-9 w-9 shrink-0 place-items-center rounded-lg border border-border/80 bg-background"
            aria-hidden="true"
          >
            <img
              v-if="release.id === 'codex'"
              src="/openai.svg"
              alt=""
              width="20"
              height="20"
              class="h-5 w-5 dark:invert"
            >
            <Blocks
              v-else
              class="h-5 w-5 text-primary"
            />
          </span>
          <span class="min-w-0 flex-1">
            <span class="flex items-center gap-1.5">
              <span class="min-w-0 truncate text-[15px] font-semibold leading-6 text-foreground">
                {{ release.name || release.id }}
              </span>
              <span
                v-if="release.source === 'official'"
                :title="t('plugins.officialBadge')"
                class="shrink-0 text-primary"
              >
                <BadgeCheck
                  class="h-3.5 w-3.5"
                  aria-hidden="true"
                />
                <span class="sr-only">{{ t('plugins.officialBadge') }}</span>
              </span>
              <span
                class="max-w-[30%] shrink-0 truncate text-xs text-muted-foreground"
                :title="release.version"
              >
                {{ release.version }}
              </span>
            </span>
            <span
              class="block truncate text-sm leading-5 text-muted-foreground"
              :title="release.description"
            >
              {{ release.description || release.formats.map(formatApiFormat).join(' · ') }}
            </span>
          </span>
          <span
            class="grid h-9 w-9 shrink-0 place-items-center"
            :class="icon === Check ? 'text-muted-foreground' : 'text-foreground'"
            :title="label"
          >
            <component
              :is="icon"
              class="h-[18px] w-[18px]"
              aria-hidden="true"
            />
            <span
              :id="rowId + index"
              class="sr-only"
            >{{ release.version }} · {{ label }}</span>
          </span>
        </button>
      </li>
    </ul>
  </div>
</template>

<script setup lang="ts">
import { computed, useId } from 'vue'
import { ArrowUp, BadgeCheck, Blocks, Check, LoaderCircle, PackageOpen, Plus, Search } from 'lucide-vue-next'
import { formatApiFormat } from '@/api/endpoints/types/apiFormat'
import type { CatalogRelease, PluginCatalog, ProviderPlugin } from '@/api/providerPlugins'
import { useI18n } from '@/i18n'
import { matchesInstalledSource } from '../utils/pluginSource'

const props = defineProps<{
  plugins: ProviderPlugin[]
  catalog: PluginCatalog
  releasesById: ReadonlyMap<string, CatalogRelease[]>
  loading: boolean
  catalogError: string
  query: string
}>()
const emit = defineEmits<{ details: [release: CatalogRelease] }>()
const { t } = useI18n()
const scopes = ['official', 'custom'] as const
const selectedScope = defineModel<(typeof scopes)[number]>('scope', { required: true })
const items = computed(() => props.catalog.plugins)
const officialStatus = computed(() => props.catalog.official_status)
const warnings = computed(() => props.catalog.custom_warnings ?? [])
const rowId = useId()
const installedPlugins = computed(() => new Map(props.plugins.map(plugin => [plugin.id, plugin])))
const scopedItems = computed(() => items.value.filter(release =>
  (release.source === 'official' ? 'official' : 'custom') === selectedScope.value,
))

function sourceKey(release: CatalogRelease) {
  return [release.source ?? 'registry', release.repository ?? '', release.id].join('|')
}

const directoryEntries = computed(() => {
  const query = props.query.trim().toLowerCase()
  const matches = query ? scopedItems.value.filter(release => [
    release.id, release.name, release.description, release.introduction, release.author, release.version, release.repository,
    ...release.formats, ...release.formats.map(formatApiFormat),
  ].some(value => value?.toLowerCase().includes(query))) : scopedItems.value

  const entries = new Map<string, CatalogRelease>()
  for (const release of matches) {
    const key = sourceKey(release)
    const previous = entries.get(key)
    if (!previous || preferredRelease(release, previous)) entries.set(key, release)
  }
  return Array.from(entries.values(), release => {
    if (installed(release)) return { release, icon: Check, label: t('plugins.installedRelease') }
    if (isUpdate(release)) return { release, icon: ArrowUp, label: t('plugins.installUpdate') }
    return { release, icon: Plus, label: t('plugins.add') }
  })
})

const emptyMessage = computed(() => {
  if (selectedScope.value === 'official') {
    if (officialStatus.value === 'not_found') return t('plugins.officialNotPublished')
    if (officialStatus.value === 'unavailable') return t('plugins.officialUnavailable')
    if (officialStatus.value === 'partial') return t('plugins.partialOfficialCatalog')
  }
  if (scopedItems.value.length) return t('plugins.noSearchResults')
  return t(selectedScope.value === 'official' ? 'plugins.noOfficialCatalog' : 'plugins.noCatalog')
})

function installed(release: CatalogRelease) {
  return installedPlugins.value.get(release.id)?.versions.some(v =>
    v.version === release.version && matchesInstalledSource(release, v, props.releasesById.get(release.id) ?? []),
  ) ?? false
}

// Only call a stable release an update when it ranks above every installed version.
// A plugin is also free to use opaque version strings, which stay installable by name.
function stableVersion(value: string) {
  const match = /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.-]+)?$/.exec(value)
  if (!match) return
  return { parts: match.slice(1, 4).map(BigInt), prerelease: !!match[4] }
}

function preferredRelease(release: CatalogRelease, previous: CatalogRelease) {
  if (Boolean(release.latest) !== Boolean(previous.latest)) return Boolean(release.latest)
  const target = stableVersion(release.version)
  if (!target || target.prerelease) return false
  const current = stableVersion(previous.version)
  if (!current || current.prerelease) return true
  const diff = target.parts.findIndex((part, i) => part !== current.parts[i])
  return diff >= 0 && target.parts[diff] > current.parts[diff]
}

function isUpdate(release: CatalogRelease) {
  if (!release.latest || (release.source !== 'official' && release.source !== 'github')) return false
  const target = stableVersion(release.version)
  const versions = installedPlugins.value.get(release.id)?.versions.filter(v => matchesInstalledSource(release, v, props.releasesById.get(release.id) ?? []))
  if (!versions?.length || !target || target.prerelease) return false
  return versions.every(({ version }) => {
    const installed = stableVersion(version)
    if (!installed) return false
    const diff = target.parts.findIndex((part, i) => part !== installed.parts[i])
    return diff < 0 ? installed.prerelease : target.parts[diff] > installed.parts[diff]
  })
}
</script>

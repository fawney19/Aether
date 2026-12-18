<template>
  <Dialog
    :open="true"
    :title="name"
    size="xl"
    no-padding
    @update:open="emit('close')"
  >
    <template #header>
      <header class="flex shrink-0 items-center gap-3 border-b border-border px-5 py-4 sm:px-6">
        <span class="grid h-12 w-12 shrink-0 place-items-center rounded-xl border border-border bg-card">
          <img
            v-if="id === 'codex'"
            src="/openai.svg"
            alt=""
            width="28"
            height="28"
            class="dark:invert"
          >
          <Blocks
            v-else
            aria-hidden="true"
            class="h-6 w-6 text-primary"
          />
        </span>
        <div class="min-w-0 flex-1">
          <h2
            ref="heading"
            tabindex="-1"
            class="break-words text-lg font-semibold leading-tight focus:outline-none"
          >
            {{ name }}
          </h2>
          <div
            v-if="author || official"
            class="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground"
          >
            <span
              v-if="author"
              class="break-words"
            >{{ t('plugins.byAuthor', { author }) }}</span>
            <span
              v-if="official"
              class="inline-flex items-center gap-1"
            >
              <BadgeCheck
                aria-hidden="true"
                class="h-3.5 w-3.5 text-primary"
              />
              {{ t('plugins.officialBadge') }}
            </span>
          </div>
        </div>
        <Button
          variant="ghost"
          size="icon"
          class="h-8 w-8 self-start rounded-full text-muted-foreground"
          :aria-label="t('ui.close')"
          :title="t('ui.close')"
          @click="emit('close')"
        >
          <X
            aria-hidden="true"
            class="h-4 w-4"
          />
        </Button>
      </header>
    </template>

    <div class="space-y-6 px-5 py-5 sm:px-6">
      <section
        v-if="shownSummary || shownIntroduction || loading || detailError"
        class="space-y-2"
      >
        <h3 class="text-sm font-semibold">
          {{ t('plugins.introduction') }}
          <span class="ml-2 text-xs font-normal text-muted-foreground">{{ focused }}</span>
        </h3>
        <p
          v-if="loading"
          role="status"
          class="text-xs text-muted-foreground"
        >
          {{ t('plugins.loadingVersion') }}
        </p>
        <button
          v-if="detailError"
          type="button"
          class="text-left text-xs text-destructive hover:underline"
          @click="loadVersion(focused)"
        >
          {{ t('plugins.detailsUnavailable') }}
        </button>
        <p
          v-if="shownSummary"
          class="whitespace-pre-line break-words text-sm leading-relaxed"
        >
          {{ shownSummary }}
        </p>
        <p
          v-if="shownIntroduction && shownIntroduction.trim() !== shownSummary?.trim()"
          class="whitespace-pre-wrap break-words text-sm leading-relaxed"
        >
          {{ shownIntroduction }}
        </p>
      </section>

      <dl
        v-if="kind === 'provider'"
        class="text-sm"
      >
        <dt class="mb-1 text-xs text-muted-foreground">
          {{ t('plugins.entryPoint') }}
        </dt>
        <dd>{{ t('plugins.providerEntryPoint') }}</dd>
        <dd
          v-if="detail?.auth"
          class="mt-1 text-xs text-muted-foreground"
        >
          {{ t(detail.auth.profile === 'api_key' ? 'plugins.usesApiKey' : 'plugins.usesCodexOAuth') }}
        </dd>
      </dl>

      <dl
        v-if="repository"
        class="text-sm"
      >
        <dt class="mb-1 text-xs text-muted-foreground">
          {{ t('plugins.repository') }}
        </dt>
        <dd>
          <a
            v-if="repositoryUrl"
            :href="repositoryUrl"
            target="_blank"
            rel="noopener noreferrer"
            class="inline-flex max-w-full items-baseline gap-1.5 text-foreground underline decoration-border underline-offset-4 hover:decoration-current"
          >
            <span class="min-w-0 break-all">{{ repository }}</span>
            <ExternalLink
              class="h-3 w-3 shrink-0"
              aria-hidden="true"
            />
          </a>
          <span
            v-else
            class="break-all"
          >{{ repository }}</span>
        </dd>
      </dl>

      <section>
        <div class="mb-1 flex items-center justify-between gap-3">
          <h3 class="text-sm font-semibold">
            {{ t('plugins.versions') }}
          </h3>
          <span
            v-if="busy"
            role="status"
            class="inline-flex items-center gap-1 text-xs text-muted-foreground"
          >
            <LoaderCircle
              class="h-3 w-3 animate-spin"
              aria-hidden="true"
            />{{ t('ui.processingc1fd812') }}
          </span>
        </div>
        <div
          v-if="error"
          role="alert"
          class="my-3 flex items-start gap-2 rounded-lg border border-destructive/30 p-3 text-sm text-destructive"
        >
          <CircleAlert
            class="mt-0.5 h-4 w-4 shrink-0"
            aria-hidden="true"
          /><span class="break-words">{{ error }}</span>
        </div>
        <table
          :aria-label="t('plugins.versions')"
          class="release-table w-full text-left text-sm"
        >
          <thead class="sr-only">
            <tr>
              <th scope="col">
                {{ t('plugins.version') }}
              </th>
              <th scope="col">
                {{ t('plugins.status') }}
              </th>
              <th scope="col">
                {{ t('plugins.actions') }}
              </th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border">
            <tr
              v-for="row in versions"
              :key="row.version"
            >
              <td class="min-w-0 py-3 pr-3">
                <button
                  v-if="row.hasDetails"
                  type="button"
                  :aria-pressed="row.version === focused"
                  :class="row.version === focused ? 'text-primary underline underline-offset-4' : 'hover:underline'"
                  class="break-all font-mono font-medium"
                  @click="loadVersion(row.version)"
                >
                  {{ row.version }}
                </button>
                <span
                  v-else
                  class="break-all font-mono font-medium"
                >{{ row.version }}</span>
                <span
                  v-if="detailFor(row)?.metadata_verified || row.verified"
                  class="ml-2 text-xs text-emerald-700 dark:text-emerald-400"
                >{{ t('plugins.versionVerified') }}</span>
                <span
                  v-if="(detailFor(row)?.formats ?? row.formats).length"
                  class="mt-0.5 block break-words text-xs text-muted-foreground"
                >
                  {{ (detailFor(row)?.formats ?? row.formats).map(formatApiFormat).join(' · ') }}
                </span>
                <span
                  v-else-if="!row.release?.has_manifest"
                  class="mt-0.5 block text-xs text-muted-foreground"
                >{{ t('plugins.verifyOnInstall') }}</span>
              </td>
              <td class="py-3 pr-3 text-xs">
                <span
                  v-if="row.installed && activeVersion === row.version"
                  class="inline-flex items-center gap-1.5 font-medium text-emerald-700 dark:text-emerald-400"
                >
                  <span
                    aria-hidden="true"
                    class="h-1.5 w-1.5 shrink-0 rounded-full bg-current"
                  />
                  {{ t('plugins.active') }}
                </span>
                <span
                  v-else-if="row.conflict"
                  class="text-muted-foreground"
                >{{ t('plugins.installedElsewhere') }}</span>
                <span
                  v-else
                  class="text-muted-foreground"
                >{{ t(row.installed ? 'plugins.installedRelease' : 'plugins.notInstalled') }}</span>
              </td>
              <td class="py-3">
                <div class="flex flex-wrap items-center gap-1.5 sm:justify-end">
                  <Button
                    v-if="!row.installed && row.release"
                    size="sm"
                    class="h-8 rounded-full px-3 text-xs"
                    :disabled="!canInstall || row.conflict"
                    @click="emit('install', row.release)"
                  >
                    {{ t('plugins.add') }}
                  </Button>
                  <template v-if="row.installed && !row.conflict">
                    <Button
                      v-if="activeVersion !== row.version"
                      size="sm"
                      variant="outline"
                      class="h-8 rounded-full px-3 text-xs"
                      :disabled="!canManage"
                      @click="emit('activate', row.version)"
                    >
                      {{ t('plugins.activate') }}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      class="h-8 rounded-full px-2 text-xs text-muted-foreground hover:text-destructive"
                      :disabled="!canManage"
                      :aria-label="t('plugins.uninstall')"
                      @click="emit('uninstall', row.version)"
                    >
                      {{ t('plugins.uninstallAll') }}
                    </Button>
                  </template>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </section>
      <div
        v-if="canUninstallAll"
        class="flex justify-end border-t border-border pt-3"
      >
        <Button
          size="sm"
          variant="ghost"
          class="gap-1.5 text-destructive hover:text-destructive"
          :disabled="!canManage"
          @click="emit('uninstall-all')"
        >
          <Trash2
            aria-hidden="true"
            class="h-3.5 w-3.5"
          />{{ t('plugins.uninstallPlugin') }}
        </Button>
      </div>
    </div>
  </Dialog>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { BadgeCheck, Blocks, CircleAlert, ExternalLink, LoaderCircle, Trash2, X } from 'lucide-vue-next'
import { Button, Dialog } from '@/components/ui'
import { useI18n } from '@/i18n'
import { formatApiFormat } from '@/api/endpoints/types/apiFormat'
import { getPluginVersion, type CatalogRelease, type InstalledPluginVersion } from '@/api/providerPlugins'

import type { PluginDetailVersion } from '../utils/pluginDetails'

const props = defineProps<{
  id: string
  name: string
  kind: string
  summary?: string
  introduction?: string
  author?: string
  repository?: string
  official?: boolean
  versions: PluginDetailVersion[]
  selectedVersion?: string
  activeVersion?: string | null
  canUninstallAll?: boolean
  busy?: boolean
  canManage: boolean
  canInstall: boolean
  error?: string
}>()
const emit = defineEmits<{
  close: []
  install: [release: CatalogRelease]
  activate: [version: string]
  uninstall: [version: string]
  'uninstall-all': []
}>()
const { t } = useI18n()
const focused = ref('')
const detail = ref<InstalledPluginVersion>()
const loading = ref(false)
const detailError = ref(false)
const shownSummary = computed(() => detail.value?.description || props.summary)
const shownIntroduction = computed(() => detail.value?.introduction || (focused.value === props.selectedVersion ? props.introduction : undefined))
function detailFor(row: PluginDetailVersion) {
  return row.version === focused.value ? detail.value : undefined
}
let request = 0
async function loadVersion(version: string) {
  const current = ++request
  const row = props.versions.find(v => v.version === version)
  focused.value = version
  detail.value = undefined
  detailError.value = false
  loading.value = !!row?.hasDetails
  if (!row?.hasDetails) return
  try {
    const result = await getPluginVersion(props.id, version, row.installed ? undefined : row.release?.source ?? 'registry')
    if (current === request) detail.value = result
  } catch {
    if (current === request) detailError.value = true
  } finally {
    if (current === request) loading.value = false
  }
}
watch([() => props.id, () => props.selectedVersion, () => props.versions.map(v => v.version + v.installed).join('|')], () => {
  void loadVersion(props.selectedVersion ?? props.versions[0]?.version ?? '')
}, { immediate: true })
const repositoryUrl = computed(() => {
  if (!props.repository) return undefined
  try {
    const url = new URL(props.repository)
    return url.protocol === 'https:' ? url.href : undefined
  } catch {
    return undefined
  }
})

const heading = ref<HTMLElement>()
let trigger: HTMLElement | null = null
onMounted(() => {
  trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null
  heading.value?.focus()
})
onUnmounted(() => {
  if (trigger?.isConnected) trigger.focus()
})
</script>

<style scoped>
@media (max-width: 639px) {
  .release-table,
  .release-table tbody { display: block; }
  .release-table tbody tr {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    gap: 0.5rem;
    padding: 0.875rem 0;
  }
  .release-table td { padding: 0; }
  .release-table td:last-child { grid-column: 1 / -1; }
}
</style>

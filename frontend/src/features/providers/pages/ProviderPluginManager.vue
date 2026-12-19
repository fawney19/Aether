<template>
  <PageContainer>
    <div class="flex items-center justify-between gap-3">
      <div
        role="tablist"
        :aria-label="t('nav.providerPluginCenter')"
        class="flex items-center gap-1"
        @keydown="navigateTabs"
      >
        <button
          v-for="item in tabs"
          :id="'tab-' + item"
          :key="item"
          type="button"
          role="tab"
          :aria-selected="tab === item"
          :tabindex="tab === item ? 0 : -1"
          :aria-controls="'panel-' + item"
          class="rounded-full px-4 py-2 text-sm font-medium transition-colors focus-visible:outline-ring"
          :class="tab === item ? 'bg-muted text-foreground' : 'text-muted-foreground hover:bg-muted/50 hover:text-foreground'"
          @click="tab = item"
        >
          {{ t(item === 'discover' ? 'plugins.tabDiscover' : 'plugins.tabMine') }}
        </button>
      </div>
      <div class="flex items-center gap-2">
        <Button
          variant="ghost"
          size="icon"
          class="h-9 w-9 rounded-full text-muted-foreground"
          :aria-label="t('plugins.refresh')"
          :title="t('plugins.refresh')"
          :disabled="refreshing"
          @click="refreshPage"
        >
          <RefreshCw
            class="h-4 w-4"
            :class="{ 'animate-spin': refreshing }"
          />
        </Button>
        <DropdownMenu
          v-if="auth.canOperateAdmin && !hostMissing"
          :modal="false"
        >
          <DropdownMenuTrigger as-child>
            <Button
              size="sm"
              class="h-9 gap-1.5 rounded-full bg-foreground px-4 text-background hover:bg-foreground/90"
            >
              {{ t('ui.add') }}<ChevronDown
                aria-hidden="true"
                class="h-3.5 w-3.5"
              />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent
            align="end"
            :side-offset="6"
            class="min-w-48 p-1.5 shadow-lg"
          >
            <DropdownMenuItem
              class="gap-2.5 py-2"
              @select="repoDialog?.show()"
            >
              <Github class="h-4 w-4" />{{ t('plugins.addCustom') }}
            </DropdownMenuItem>
            <DropdownMenuItem
              class="gap-2.5 py-2"
              :disabled="!canManage"
              @select="openInstall"
            >
              <PackageOpen class="h-4 w-4" />{{ t('plugins.installStaged') }}
            </DropdownMenuItem>
            <DropdownMenuItem
              as-child
              class="gap-2.5 py-2"
            >
              <a
                :href="submissionUrl"
                target="_blank"
                rel="noopener noreferrer"
              >
                <ExternalLink class="h-4 w-4" />{{ t('plugins.submitPlugin') }}
              </a>
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </div>
    <div class="mx-auto mt-8 w-full max-w-5xl sm:mt-10">
      <header class="mb-7 flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h1 class="font-sans text-2xl font-semibold tracking-tight">
            {{ t('nav.providerPluginCenter') }}
          </h1>
          <p
            v-if="loaded"
            class="mt-1 text-sm text-muted-foreground"
          >
            {{ t('plugins.installedCount', { count: plugins.length }) }}
          </p>
        </div>
        <div class="relative w-full sm:w-64">
          <Search
            aria-hidden="true"
            class="pointer-events-none absolute left-4 top-1/2 z-10 h-4 w-4 -translate-y-1/2 text-muted-foreground"
          />
          <Input
            v-model="queries[tab]"
            type="search"
            class="h-10 rounded-full border-border bg-background pl-10"
            :aria-label="searchLabel"
            :placeholder="searchLabel"
          />
        </div>
      </header>
      <div
        v-if="pageErrors.length && !details && !installOpen"
        role="alert"
        class="mb-4 flex flex-wrap items-center gap-2 rounded-md border border-destructive/30 p-3 text-sm"
      >
        <CircleAlert class="h-4 w-4 shrink-0 text-destructive" />
        <div class="min-w-0 flex-1">
          <p
            v-for="message in pageErrors"
            :key="message"
            class="break-words"
          >
            {{ message }}
          </p>
        </div>
        <Button
          variant="outline"
          size="sm"
          :disabled="refreshing"
          @click="refreshPage"
        >
          <RefreshCw class="h-3.5 w-3.5" />{{ t('plugins.refresh') }}
        </Button>
      </div>
      <section
        v-show="tab === 'discover'"
        id="panel-discover"
        role="tabpanel"
        aria-labelledby="tab-discover"
      >
        <ProviderPluginCatalog
          v-if="!hostMissing"
          v-model:scope="catalogScope"
          :catalog="catalog"
          :releases-by-id="releasesById"
          :loading="catalogLoading"
          :catalog-error="catalogError"
          :plugins="plugins"
          :query="queries.discover"
          @details="openCatalogDetails"
        />
      </section>
      <section
        v-show="tab === 'mine'"
        id="panel-mine"
        role="tabpanel"
        aria-labelledby="tab-mine"
        class="space-y-3"
      >
        <p
          v-if="busy && !loaded"
          role="status"
          class="py-8 text-center text-sm text-muted-foreground"
        >
          {{ t('plugins.loading') }}
        </p>
        <div
          v-if="loaded && !filteredPlugins.length && !error"
          class="py-16 text-center"
        >
          <component
            :is="plugins.length ? Search : PackageOpen"
            aria-hidden="true"
            class="mx-auto mb-4 h-12 w-12 text-muted-foreground/50"
          />
          <p
            role="status"
            class="text-muted-foreground"
          >
            {{ t(plugins.length ? 'plugins.noSearchResults' : 'plugins.empty') }}
          </p>
        </div>

        <div
          v-if="filteredPlugins.length"
          class="grid grid-cols-1 gap-x-10 gap-y-1 lg:grid-cols-2"
        >
          <article
            v-for="plugin in filteredPlugins"
            :key="plugin.id"
            class="flex min-w-0 items-center gap-1 py-1"
          >
            <button
              type="button"
              aria-haspopup="dialog"
              :aria-label="plugin.name"
              class="flex min-w-0 flex-1 items-center gap-3 rounded-xl py-2 pl-2 text-left hover:bg-muted/40 focus-visible:outline-ring"
              @click="openDetails({ id: plugin.id })"
            >
              <span class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-border bg-card">
                <img
                  v-if="plugin.id === 'codex'"
                  src="/openai.svg"
                  alt=""
                  width="20"
                  height="20"
                  class="h-5 w-5 dark:invert"
                >
                <Blocks
                  v-else
                  aria-hidden="true"
                  class="h-5 w-5 text-primary"
                />
              </span>
              <span class="block min-w-0 flex-1">
                <span class="flex flex-wrap items-baseline gap-x-2">
                  <span class="break-words text-sm font-semibold">
                    {{ plugin.name }}
                  </span>
                  <span class="inline-flex items-center gap-1 text-xs text-muted-foreground">
                    <span
                      aria-hidden="true"
                      :class="plugin.active_version ? 'bg-emerald-500' : 'bg-muted-foreground/50'"
                      class="h-1.5 w-1.5 shrink-0 rounded-full"
                    />
                    <span
                      v-if="plugin.active_version"
                      class="sr-only"
                    >{{ t('plugins.active') }}</span>
                    {{ plugin.active_version || t('plugins.inactive') }}
                  </span>
                </span>
                <span
                  :title="plugin.summary"
                  class="mt-0.5 line-clamp-2 break-words text-sm leading-5 text-muted-foreground"
                >
                  {{ plugin.summary }}
                </span>
              </span>
            </button>
            <div class="flex shrink-0 items-center gap-0.5">
              <Button
                variant="ghost"
                size="icon"
                class="h-8 w-8 rounded-full"
                aria-haspopup="dialog"
                :aria-label="t('plugins.manageVersions')"
                :title="t('plugins.manageVersions')"
                @click="openDetails({ id: plugin.id })"
              >
                <Settings
                  aria-hidden="true"
                  class="h-4 w-4"
                />
              </Button>
              <Button
                variant="ghost"
                size="sm"
                class="h-8 gap-1 rounded-full px-2 text-xs text-muted-foreground hover:text-destructive"
                :disabled="!canManage"
                @click="removePlugin(plugin)"
              >
                <Trash2
                  aria-hidden="true"
                  class="h-3.5 w-3.5"
                />
                {{ t('plugins.uninstallAll') }}
              </Button>
            </div>
          </article>
        </div>
      </section>
    </div>
    <ProviderPluginRepositories
      v-if="auth.canOperateAdmin && !hostMissing"
      ref="repoDialog"
      @registered="showAddedRepository"
    />

    <ProviderPluginDetails
      v-if="details"
      v-bind="details"
      :busy="busy"
      :can-manage="canManage"
      :can-install="canManage && !catalogLoading"
      :error="pageErrors.join(' · ')"
      @close="selection = undefined"
      @install="installRelease"
      @activate="activate(details.id, $event)"
      @uninstall="remove(details.id, $event, details.activeVersion === $event)"
      @uninstall-all="selectedPlugin && details.canUninstallAll && removePlugin(selectedPlugin)"
    />

    <Dialog
      v-if="auth.canOperateAdmin && !hostMissing"
      v-model="installOpen"
      :title="t('plugins.installStaged')"
      size="md"
    >
      <form
        id="install-provider-plugin"
        class="space-y-4 py-2"
        @submit.prevent="install"
      >
        <p class="text-sm text-muted-foreground">
          {{ t('plugins.installHint') }}
        </p>
        <label class="grid gap-1.5 text-sm font-medium">
          {{ t('plugins.id') }}
          <Input
            v-model="id"
            required
            pattern="[a-z][a-z0-9\-]{0,63}"
            placeholder="codex"
            :disabled="busy"
          />
        </label>
        <label class="grid gap-1.5 text-sm font-medium">
          {{ t('plugins.version') }}
          <Input
            v-model="version"
            required
            pattern="[a-zA-Z0-9][a-zA-Z0-9._\-]{0,63}"
            placeholder="1.0.0"
            :disabled="busy"
          />
        </label>
        <p
          v-if="actionError"
          role="alert"
          class="text-sm text-destructive"
        >
          {{ actionError }}
        </p>
      </form>
      <template #footer>
        <Button
          type="submit"
          form="install-provider-plugin"
          :disabled="!canManage || !id.trim() || !version.trim()"
        >
          <Download class="h-4 w-4" />{{ t('plugins.install') }}
        </Button>
        <Button
          variant="outline"
          :disabled="busy"
          @click="installOpen = false"
        >
          {{ t('plugins.cancel') }}
        </Button>
      </template>
    </Dialog>
  </PageContainer>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { Blocks, ChevronDown, CircleAlert, Download, ExternalLink, Github, PackageOpen, RefreshCw, Search, Settings, Trash2 } from 'lucide-vue-next'
import { PageContainer } from '@/components/layout'
import ProviderPluginCatalog from '../components/ProviderPluginCatalog.vue'
import ProviderPluginDetails from '../components/ProviderPluginDetails.vue'
import ProviderPluginRepositories from '../components/ProviderPluginRepositories.vue'
import { Button, Dialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, Input } from '@/components/ui'
import { useI18n } from '@/i18n'
import { useAuthStore } from '@/stores/auth'
import { useConfirm } from '@/composables/useConfirm'
import { usePluginInventory } from '../composables/usePluginInventory'
import { usePluginCatalog } from '../composables/usePluginCatalog'
import { sameCatalogSource } from '../utils/pluginSource'
import { installedCard, pluginDetails, type PluginSelection } from '../utils/pluginDetails'
import { activateProviderPlugin, getPluginImpact, installProviderPlugin, uninstallProviderPlugin, uninstallProviderPluginVersion, type CatalogRelease, type ProviderPlugin } from '@/api/providerPlugins'

const { t } = useI18n()
const auth = useAuthStore()
// A retry is explicit and can discover a host enabled after login.
const hostMissing = ref(auth.user?.provider_plugins_configured === false)
const { confirm, confirmDanger } = useConfirm()
const tabs = ['discover', 'mine'] as const
const tab = ref<(typeof tabs)[number]>('discover')
const queries = ref({ discover: '', mine: '' })
const searchLabel = computed(() => t(tab.value === 'discover' ? 'plugins.searchCatalog' : 'plugins.searchInstalled'))
const catalogScope = ref<'official' | 'custom'>('official')
const { catalog, releasesById, catalogLoading, catalogError, refreshCatalog } = usePluginCatalog()
const { plugins, loaded, busy, canManage, listError, actionError, refreshInstalled, change } = usePluginInventory()
const repoDialog = ref<InstanceType<typeof ProviderPluginRepositories>>()
const submissionUrl = computed(() => catalog.value.official_status === 'not_found'
  ? 'https://github.com/fawney19/Aether'
  : 'https://github.com/fawney19/Aether/tree/main/plugins/catalog')
const refreshing = computed(() => busy.value || (catalogLoading.value && !listError.value))
const error = computed(() => actionError.value || listError.value)
const pageErrors = computed(() => {
  if (hostMissing.value) return [t('plugins.hostNotConfigured')]
  const messages = [error.value, tab.value === 'discover' && catalogError.value]
  return [...new Set(messages.filter((message): message is string => !!message))]
})
const installOpen = ref(false)
const id = ref('')
const version = ref('')
const selection = ref<PluginSelection>()
const installedCards = computed(() => plugins.value.map(plugin => installedCard(plugin, releasesById.value.get(plugin.id) ?? [])))
const filteredPlugins = computed(() => {
  const query = queries.value.mine.trim().toLowerCase()
  return installedCards.value.filter(plugin => plugin.fields.some(field => field?.toLowerCase().includes(query)))
})

const selectedPlugin = computed(() => installedCards.value.find(plugin => plugin.id === selection.value?.id))
const details = computed(() => selection.value && pluginDetails(selection.value, selectedPlugin.value, releasesById.value.get(selection.value.id) ?? []))

function openDetails(value: PluginSelection) {
  actionError.value = ''
  selection.value = value
}

function openCatalogDetails(release: CatalogRelease) {
  openDetails({ id: release.id, release })
}

function installRelease(release: CatalogRelease) {
  if (catalogLoading.value || !releasesById.value.get(release.id)?.some(item =>
    item.version === release.version && sameCatalogSource(item, release))) return
  return change(() => installProviderPlugin(release.id, release.version, release.source ?? 'registry'))
}

function navigateTabs(event: KeyboardEvent) {
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
  event.preventDefault()
  const other = tab.value === 'discover' ? 'mine' : 'discover'
  tab.value = event.key === 'Home' ? 'discover' : event.key === 'End' ? 'mine' : other
  document.getElementById(`tab-${tab.value}`)?.focus()
}

function refreshPage() {
  if (refreshing.value) return
  hostMissing.value = false
  void refreshInstalled()
  if (!catalogLoading.value) void refreshCatalog()
}

function activate(plugin: string, version: string) {
  return change(() => activateProviderPlugin(plugin, version), async () => {
    const providers = await getPluginImpact(plugin)
    return !providers.length || confirm({
      variant: 'warning',
      title: t('plugins.activate'),
      message: t('plugins.impact', {
        plugin, version, count: providers.length,
        names: providers.map(p => p.name).join(', '),
      }),
      confirmText: t('plugins.activate'),
    })
  })
}

function showAddedRepository() {
  tab.value = 'discover'
  catalogScope.value = 'custom'
  void refreshCatalog()
}

function openInstall() {
  actionError.value = ''
  installOpen.value = true
}

function install() {
  return change(async () => {
    await installProviderPlugin(id.value.trim(), version.value.trim())
    installOpen.value = false
    tab.value = 'mine'
    id.value = ''
    version.value = ''
  })
}

function remove(plugin: string, release: string, active: boolean) {
  const message = t(active ? 'plugins.confirmUninstallActive' : 'plugins.confirmUninstall', { plugin, release })
  return change(
    () => uninstallProviderPluginVersion(plugin, release),
    () => confirmDanger(message, t('plugins.uninstall'), t('plugins.uninstall')),
  )
}

function removePlugin(plugin: ProviderPlugin & { name: string }) {
  const message = t('plugins.confirmUninstallAll', { plugin: plugin.name, count: plugin.versions.length })
  return change(
    () => uninstallProviderPlugin(plugin.id),
    () => confirmDanger(message, t('plugins.uninstallPlugin'), t('plugins.uninstallAll')),
  )
}

watch(releasesById, index => {
  const selected = selection.value?.release
  if (!selected) return
  const release = index.get(selected.id)?.find(item =>
    item.version === selected.version && sameCatalogSource(item, selected))
  selection.value = release ? { id: release.id, release } : undefined
})

watch(plugins, () => {
  if (!selection.value?.release && !selectedPlugin.value) selection.value = undefined
})
onMounted(() => {
  if (!hostMissing.value) refreshPage()
})
</script>

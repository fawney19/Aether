import { computed, ref, shallowRef } from 'vue'
import { getPluginCatalog, type CatalogRelease, type PluginCatalog } from '@/api/providerPlugins'
import { useI18n } from '@/i18n'
import { parseApiError } from '@/utils/errorParser'

function normalizeCatalog(catalog: PluginCatalog): PluginCatalog {
  if (catalog.official_status) return catalog
  // Older hosts mixed official and custom repository warnings in the same list.
  const warnings = catalog.warnings ?? []
  const official = (warning: string) => warning.startsWith('Official catalog:')
  return {
    ...catalog,
    official_status: warnings.some(official) ? 'unavailable' : undefined,
    custom_warnings: catalog.custom_warnings ?? warnings.filter(warning => !official(warning)),
  }
}

export function usePluginCatalog() {
  const { t } = useI18n()
  const catalog = shallowRef<PluginCatalog>({ plugins: [] })
  const releasesById = computed(() => {
    const index = new Map<string, CatalogRelease[]>()
    for (const release of catalog.value.plugins) {
      const versions = index.get(release.id)
      if (versions) versions.push(release)
      else index.set(release.id, [release])
    }
    return index
  })
  const catalogLoading = ref(false)
  const catalogError = ref('')
  let request = 0

  async function refreshCatalog() {
    const current = ++request
    catalogLoading.value = true
    catalogError.value = ''
    try {
      const result = await getPluginCatalog()
      if (current === request) catalog.value = normalizeCatalog(result)
    } catch (err) {
      if (current !== request) return
      // The details dialog and both tabs must drop unavailable releases together.
      catalog.value = { plugins: [] }
      catalogError.value = parseApiError(err, t('plugins.error'))
    } finally {
      if (current === request) catalogLoading.value = false
    }
  }

  return { catalog, releasesById, catalogLoading, catalogError, refreshCatalog }
}

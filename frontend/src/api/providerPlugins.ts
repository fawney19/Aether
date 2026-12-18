import { translate } from '@/i18n'
import client from './client'

interface PluginMetadata {
  metadata_verified?: boolean
  has_manifest?: boolean
  auth?: { profile: 'api_key' | 'codex_oauth' }
  capabilities?: { stream: boolean; websocket: boolean; model_discovery: boolean; quota_query: boolean }
  kind?: string
  provider_type?: string
  provider_type_inferred?: boolean
  name?: string
  description?: string
  introduction?: string
  author?: string
}

export interface InstalledPluginVersion extends PluginMetadata {
  version: string
  formats: string[]
  source?: string
  repository?: string
}

export interface ProviderPlugin {
  id: string
  active_version: string | null
  versions: InstalledPluginVersion[]
}

const path = '/api/admin/provider-plugins'

function changedDuringRead(): never {
  throw new Error(translate('plugins.changedDuringRead'))
}

// The host pages by version. Accept a single unpaged response from legacy
// hosts but never publish a truncated or inconsistent multi-page snapshot.
async function readPages<T extends { total?: number }>(
  url: string,
  consume: (page: T) => number,
  timeout?: number,
): Promise<T> {
  let offset = 0
  let total: number | undefined
  while (true) {
    const { data } = await client.get<T>(url, {
      params: { summary: true, limit: 100, offset },
      ...(timeout ? { timeout } : {}),
    })
    if (offset && total !== data.total) changedDuringRead()
    total = data.total
    const count = consume(data)
    offset += count
    if (total === undefined || offset === total) return data
    if (!count || !Number.isSafeInteger(total) || offset > total) changedDuringRead()
  }
}

export async function listProviderPlugins(): Promise<ProviderPlugin[]> {
  const byId = new Map<string, ProviderPlugin>()
  const seen = new Set<string>()
  await readPages<{ plugins: ProviderPlugin[]; total?: number }>(path, page => {
    let count = 0
    for (const item of page.plugins) {
      const saved = byId.get(item.id)
      if (saved && saved.active_version !== item.active_version) changedDuringRead()
      for (const { version } of item.versions) {
        const key = `${item.id}@${version}`
        if (seen.has(key)) changedDuringRead()
        seen.add(key)
      }
      if (saved) saved.versions.push(...item.versions)
      else byId.set(item.id, { ...item, versions: [...item.versions] })
      count += item.versions.length
    }
    return count
  })
  return Array.from(byId.values())
}

export interface CatalogRelease extends PluginMetadata {
  id: string
  version: string
  formats: string[]
  source?: 'registry' | 'github' | 'official'
  repository?: string
  latest?: boolean
}

export interface PluginCatalog {
  total?: number
  plugins: CatalogRelease[]
  warnings?: string[]
  official_status?: 'ready' | 'not_found' | 'unavailable' | 'partial'
  custom_warnings?: string[]
}

export async function getPluginCatalog(): Promise<PluginCatalog> {
  const plugins: CatalogRelease[] = []
  const seen = new Set<string>()
  const last = await readPages<PluginCatalog>(`${path}/catalog`, page => {
    for (const release of page.plugins) {
      // Official and custom repositories can publish the same version.
      const key = JSON.stringify([release.id, release.version, release.source ?? 'registry', release.repository])
      if (seen.has(key)) changedDuringRead()
      seen.add(key)
      plugins.push(release)
    }
    return page.plugins.length
  }, 120_000)
  return { ...last, plugins }
}

export interface PluginRepository {
  url: string
  id: string
}

export async function listPluginRepositories(): Promise<PluginRepository[]> {
  const { data } = await client.get<{ repositories: PluginRepository[] }>(`${path}/repositories`)
  return data.repositories
}

export async function addPluginRepository(url: string) {
  await client.post(`${path}/repositories`, { url }, { timeout: 120_000 })
}

export async function installProviderPlugin(id: string, version: string, source?: CatalogRelease['source']) {
  await client.post(`${path}/install`, { id, version, source }, { timeout: 310_000 })
}

export async function activateProviderPlugin(id: string, version: string) {
  await client.post(`${path}/${encodeURIComponent(id)}/activate`, { version })
}

export async function uninstallProviderPlugin(id: string) {
  await client.delete(`${path}/${encodeURIComponent(id)}`)
}

export async function uninstallProviderPluginVersion(id: string, version: string) {
  await client.delete(`${path}/${encodeURIComponent(id)}/versions/${encodeURIComponent(version)}`)
}

export async function getPluginVersion(id: string, version: string, source?: CatalogRelease['source']) {
  const { data } = await client.get<InstalledPluginVersion>(
    `${path}/${encodeURIComponent(id)}/versions/${  encodeURIComponent(version)}`,
    { params: { source }, timeout: 60_000 },
  )
  return data
}

export async function getActivePluginCapabilities(id: string) {
  const { data } = await client.get<{ active_version: string | null; formats: string[] }>(
    `${path}/${encodeURIComponent(id)}/capabilities`,
  )
  return data
}

export async function getPluginImpact(id: string) {
  const { data } = await client.get<{ providers: { id: string; name: string; is_active: boolean }[] }>(
    `${path}/${encodeURIComponent(id)}/impact`,
  )
  return data.providers
}

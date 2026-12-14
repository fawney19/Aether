import client from './client'

interface PluginMetadata {
  metadata_verified?: boolean
  has_manifest?: boolean
  auth?: { profile: 'api_key' | 'codex_oauth' }
  capabilities?: { stream: boolean; websocket: boolean; model_discovery: boolean; quota_query: boolean }
  kind?: string
  provider_type?: string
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

export async function listProviderPlugins(): Promise<ProviderPlugin[]> {
  // The host pages by version, so a single plugin may span multiple pages.
  const byId = new Map<string, ProviderPlugin>()
  let offset = 0
  while (true) {
    const { data } = await client.get<{ plugins: ProviderPlugin[]; total?: number }>(path, {
      params: { summary: true, limit: 100, offset },
    })
    let count = 0
    for (const item of data.plugins) {
      const saved = byId.get(item.id)
      if (saved) saved.versions.push(...item.versions)
      else byId.set(item.id, { ...item, versions: [...item.versions] })
      count += item.versions.length
    }
    offset += count
    if (!count || !data.total || offset >= data.total) break
  }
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
  while (true) {
    const { data } = await client.get<PluginCatalog>(`${path  }/catalog`, {
      timeout: 120_000, params: { summary: true, limit: 100, offset: plugins.length },
    })
    plugins.push(...data.plugins)
    if (!data.plugins.length || !data.total || plugins.length >= data.total) return { ...data, plugins }
  }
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
    `${path  }/${  encodeURIComponent(id)  }/versions/${  encodeURIComponent(version)}`,
    { params: { source }, timeout: 60_000 },
  )
  return data
}

export async function getActivePluginCapabilities(id: string) {
  const { data } = await client.get<{ active_version: string | null; formats: string[] }>(
    `${path  }/${  encodeURIComponent(id)  }/capabilities`,
  )
  return data
}

export async function getPluginImpact(id: string) {
  const { data } = await client.get<{ providers: { id: string; name: string; is_active: boolean }[] }>(
    `${path  }/${  encodeURIComponent(id)  }/impact`,
  )
  return data.providers
}

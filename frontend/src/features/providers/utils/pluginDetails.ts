import type { CatalogRelease, ProviderPlugin } from '@/api/providerPlugins'
import { formatApiFormat } from '@/api/endpoints/types/apiFormat'
import { matchesInstalledSource, sameCatalogSource } from './pluginSource'

export interface PluginSelection {
  id: string
  release?: CatalogRelease
}

export interface PluginDetailVersion {
  version: string
  formats: string[]
  installed: boolean
  verified?: boolean
  hasDetails?: boolean
  conflict?: boolean
  release?: CatalogRelease
}

function installedMetadata(plugin: ProviderPlugin, catalog: CatalogRelease[]) {
  const installed = plugin.versions.find(v => v.version === plugin.active_version) ?? plugin.versions[0]
  const candidates = installed && catalog.filter(r => r.id === plugin.id && matchesInstalledSource(r, installed, catalog))
  const release = candidates?.find(r => r.version === installed.version) ?? candidates?.find(r => r.latest) ?? candidates?.[0]
  return { installed, release }
}

export function pluginDetails(selection: PluginSelection, plugin: ProviderPlugin | undefined, catalog: CatalogRelease[]) {
  const { id, release: selected } = selection
  const current = plugin && installedMetadata(plugin, catalog)
  const release = selected ?? current?.release
  const versions = plugin?.versions ?? []
  const installedByVersion = new Map(versions.map(v => [v.version, v]))
  const scopedInstalled = selected ? versions.filter(v => matchesInstalledSource(selected, v, catalog)) : versions
  const rows = new Map<string, PluginDetailVersion>()
  if (release) {
    for (const item of [release, ...catalog.filter(r => sameCatalogSource(r, release))]) {
      if (rows.has(item.version)) continue
      const local = installedByVersion.get(item.version)
      rows.set(item.version, {
        version: item.version,
        formats: item.formats,
        installed: false,
        verified: item.metadata_verified,
        hasDetails: item.metadata_verified !== undefined,
        conflict: !!local && !matchesInstalledSource(item, local, catalog),
        release: item,
      })
    }
  }
  for (const local of scopedInstalled) {
    rows.set(local.version, { version: local.version, formats: local.formats, installed: true, verified: local.metadata_verified, hasDetails: local.metadata_verified !== undefined })
  }
  const local = selected ? scopedInstalled.find(v => v.version === selected.version) : current?.installed
  const name = release?.name || local?.name || (id === 'codex' ? 'Codex' : id)
  return {
    id, name,
    selectedVersion: selected?.version ?? local?.version ?? release?.version,
    kind: release?.kind ?? local?.kind ?? 'provider',
    summary: release?.description || local?.description,
    introduction: release?.introduction || local?.introduction,
    author: release?.author || local?.author,
    repository: release?.repository || local?.repository,
    official: (release?.source ?? local?.source) === 'official',
    versions: Array.from(rows.values()),
    activeVersion: plugin?.active_version,
    canUninstallAll: versions.length > 0 && scopedInstalled.length === versions.length,
  }
}

export function installedCard(plugin: ProviderPlugin, catalog: CatalogRelease[]) {
  const { installed, release } = installedMetadata(plugin, catalog)
  const name = release?.name || installed?.name || (plugin.id === 'codex' ? 'Codex' : plugin.id)
  const formats = [...new Set(plugin.versions.flatMap(v => v.formats))]
  const summary = release?.description || installed?.description || formats.map(formatApiFormat).join(' · ')
  const installedByVersion = new Map(plugin.versions.map(v => [v.version, v]))
  const matchingReleases = catalog.filter(item => {
    const version = installedByVersion.get(item.version)
    return item.id === plugin.id && version && matchesInstalledSource(item, version, catalog)
  })
  const fields = [plugin.id, name, summary, release?.author, ...formats, ...formats.map(formatApiFormat),
    ...matchingReleases.flatMap(v => [v.name, v.author, v.description, v.introduction]),
    ...plugin.versions.flatMap(v => [v.version, v.name, v.author, v.description, v.introduction])]
  return { ...plugin, name, summary, fields }
}

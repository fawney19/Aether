import type { CatalogRelease, InstalledPluginVersion } from '@/api/providerPlugins'

function samePluginSource(release: CatalogRelease, installed: InstalledPluginVersion) {
  if (release.source === 'official' || installed.source === 'official') {
    return release.source === 'official' && installed.source === 'official'
      && !!release.repository && installed.repository === release.repository
  }
  // Legacy installations have no recorded source. They can match custom catalog entries only.
  if (!installed.source) return true
  if ((release.source ?? 'registry') !== installed.source) return false
  return !installed.repository || installed.repository === release.repository
}

export function sameCatalogSource(first: CatalogRelease, second: CatalogRelease) {
  return first.id === second.id
    && (first.source ?? 'registry') === (second.source ?? 'registry')
    && first.repository === second.repository
}

export function matchesInstalledSource(release: CatalogRelease, installed: InstalledPluginVersion, catalog: CatalogRelease[]) {
  if (!samePluginSource(release, installed)) return false
  if (installed.source) return true

  // A legacy installation has no receipt. Attribute it only to an unambiguous custom source.
  const candidates = catalog.filter(item => item.id === release.id && item.source !== 'official')
  const exact = candidates.filter(item => item.version === installed.version)
  return (exact.length ? exact : candidates).every(item => sameCatalogSource(item, release))
}

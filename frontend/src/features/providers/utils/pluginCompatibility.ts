import type { ProviderType } from '@/api/endpoints/types'
import type { InstalledPluginVersion } from '@/api/providerPlugins'

const relayFormats = new Set(['openai:chat', 'openai:responses', 'claude:messages', 'gemini:generate_content'])

/** Match PluginRelease::check_provider_type in aether-provider-catalog. For old
 * manifests the host's inferred type is a default for new providers. Existing
 * bindings can keep either compatible provider type. */
export function pluginProviderType(
  id: string,
  release: InstalledPluginVersion,
  fixedType?: ProviderType,
): 'custom' | 'codex' | undefined {
  const { formats, kind, provider_type: declared, capabilities } = release
  if (!formats.length || formats.length !== new Set(formats).size || formats.some(f => !relayFormats.has(f))) return
  if (capabilities && (!capabilities.stream || capabilities.websocket || capabilities.model_discovery || capabilities.quota_query)) return

  const legacy = kind == null && declared == null
  if (!legacy && (kind !== 'provider' || (declared !== 'custom' && declared !== 'codex'))) return
  const responses = formats.includes('openai:responses')
  const type = fixedType ?? declared ?? (id === 'codex' && responses ? 'codex' : 'custom')
  if (type !== 'custom' && type !== 'codex') return
  if (type === 'codex' && !responses) return
  if (!release.provider_type_inferred) {
    if (!legacy && type !== declared) return
    const profile = type === 'codex' ? 'codex_oauth' : 'api_key'
    if (release.auth && release.auth.profile !== profile) return
  }
  return type
}

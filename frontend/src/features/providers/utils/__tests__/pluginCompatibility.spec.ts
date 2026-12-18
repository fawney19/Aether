import { describe, expect, it } from 'vitest'
import { pluginProviderType } from '../pluginCompatibility'

const legacy = { version: '1', formats: ['openai:responses'] }
const declared = { ...legacy, kind: 'provider', provider_type: 'custom', auth: { profile: 'api_key' as const } }

describe('plugin binding compatibility', () => {
  it('uses host defaults for new providers and keeps compatible legacy bindings', () => {
    expect(pluginProviderType('codex', legacy)).toBe('codex')
    expect(pluginProviderType('other', legacy)).toBe('custom')
    expect(pluginProviderType('codex', legacy, 'custom')).toBe('custom')
    expect(pluginProviderType('other', legacy, 'codex')).toBe('codex')
    const inferred = { ...declared, provider_type_inferred: true }
    expect(pluginProviderType('other', inferred, 'codex')).toBe('codex')
    expect(pluginProviderType('other', { ...inferred, formats: ['openai:chat'] }, 'codex')).toBeUndefined()
  })

  it('honors explicit type and authentication restrictions', () => {
    expect(pluginProviderType('codex', declared)).toBe('custom')
    expect(pluginProviderType('other', declared, 'codex')).toBeUndefined()
    expect(pluginProviderType('other', { ...declared, provider_type: 'codex' })).toBeUndefined()
    expect(pluginProviderType('other', { ...legacy, kind: 'provider' })).toBeUndefined()
    expect(pluginProviderType('other', { ...declared, kind: 'other' })).toBeUndefined()
  })

  it('rejects unsupported, duplicate and empty formats and incompatible capabilities on legacy versions', () => {
    for (const formats of [[], ['unsupported'], ['openai:chat', 'openai:chat']]) {
      expect(pluginProviderType('other', { ...legacy, formats })).toBeUndefined()
    }
    const capabilities = { stream: true, websocket: true, model_discovery: false, quota_query: false }
    expect(pluginProviderType('other', { ...legacy, capabilities })).toBeUndefined()
  })
})

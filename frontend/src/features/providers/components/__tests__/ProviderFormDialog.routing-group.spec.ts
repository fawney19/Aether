import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import type { ProviderWithEndpointsSummary } from '@/api/endpoints/types'
import ProviderFormDialog from '../ProviderFormDialog.vue'

const api = vi.hoisted(() => ({ createProvider: vi.fn(), updateProvider: vi.fn() }))
vi.mock('@/api/endpoints', () => ({ ...api, normalizePoolAdvancedConfig: () => null }))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ success: vi.fn(), error: vi.fn() }) }))
vi.mock('@/api/providerPlugins', () => ({
  listProviderPlugins: vi.fn().mockResolvedValue([
    { id: 'chat-only', active_version: '1.0', versions: [{ version: '1.0', formats: ['openai:chat'] }] },
    { id: 'codex', active_version: '1.1', versions: [{ version: '1.1', name: 'Codex', author: 'Aether', formats: ['openai:responses'] }] },
    { id: 'team-relay', active_version: '2.0', versions: [{ version: '2.0', name: 'Team Relay', author: 'Alice', kind: 'provider', provider_type: 'codex', formats: ['openai:responses'] }] },
    { id: 'inactive', active_version: null, versions: [{ version: '3.0', name: 'Claude Relay', author: 'Bob', kind: 'provider', provider_type: 'custom', formats: ['claude:messages'] }] },
  ]),
}))

let app: App | null = null
let root: HTMLElement | null = null

async function settle() {
  for (let index = 0; index < 4; index += 1) { await Promise.resolve(); await nextTick() }
}

async function mountDialog(props: { routingGroupId?: string; routingGroupName?: string; provider?: ProviderWithEndpointsSummary } = {}) {
  root = document.createElement('div')
  document.body.appendChild(root)
  app = createApp(ProviderFormDialog, { modelValue: true, ...props })
  app.mount(root)
  await settle()
}

async function submit(text: string) {
  const button = [...document.body.querySelectorAll<HTMLButtonElement>('button')].find(item => item.textContent?.trim() === text)
  expect(button).toBeDefined()
  button!.click()
  await settle()
}

async function nameProvider() {
  const input = document.body.querySelector<HTMLInputElement>('#name')!
  input.value = 'New Provider'
  input.dispatchEvent(new Event('input', { bubbles: true }))
  await nextTick()
}

function typeTrigger() {
  return document.querySelector<HTMLButtonElement>('#provider-type[role="combobox"]')!
}

async function openTypes() {
  typeTrigger().dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
  await settle()
  const list = document.querySelector<HTMLElement>('[role="listbox"]')
  if (!list) throw new Error('Provider type list did not open')
  return list
}

function option(list: HTMLElement, label: string) {
  const item = Array.from(list.querySelectorAll<HTMLElement>('[role="option"]')).find(el => el.textContent?.trim() === label)
  if (!item) throw new Error(`Missing provider type option: ${label}`)
  return item
}

async function chooseType(list: HTMLElement, label: string) {
  option(list, label).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
  await settle()
}

beforeEach(() => {
  vi.clearAllMocks()
  api.createProvider.mockResolvedValue({ id: 'new-provider' })
  api.updateProvider.mockResolvedValue({ id: 'existing-provider' })
})

afterEach(() => { app?.unmount(); root?.remove(); document.body.innerHTML = ''; app = null; root = null })

describe('ProviderFormDialog provider types', () => {
  it('groups installed plugins below built-ins, and applies a third-party Codex plugin with its declared account type', async () => {
    await mountDialog()
    expect(document.body.textContent).not.toContain('反代适配器')
    const list = await openTypes()
    expect(Array.from(list.querySelectorAll('[role="group"]'), el => el.getAttribute('aria-label'))).toEqual(['系统内置', '已安装插件'])
    expect(option(list, 'Codex').closest('[role="group"]')?.getAttribute('aria-label')).toBe('系统内置')
    expect(option(list, 'Claude Relay（Bob · 3.0 · 未启用）').getAttribute('aria-disabled')).toBe('true')
    await chooseType(list, 'Team Relay（Alice · 2.0）')
    expect(typeTrigger().textContent).toContain('Team Relay（Alice · 2.0）')
    expect(document.querySelector('[data-testid="codex-fingerprint-convergence-setting"]')).toBeTruthy()
    await nameProvider()
    await submit('创建')
    expect(api.createProvider).toHaveBeenCalledWith(expect.objectContaining({
      provider_type: 'codex', config: { provider_plugin_id: 'team-relay' },
    }))
  })

  it('edits a previously bound Codex provider and clears only its plugin binding when switching back to built-in Codex', async () => {
    await mountDialog({ provider: { id: 'p', name: 'Codex', provider_type: 'codex', provider_plugin_id: 'codex' } as ProviderWithEndpointsSummary })
    expect(typeTrigger().textContent).toContain('Codex（Aether · 1.1）')
    const list = await openTypes()
    expect(list.textContent).not.toContain('chat-only')
    await chooseType(list, 'Codex')
    await submit('保存')
    expect(api.updateProvider.mock.calls[0]![1].config).toEqual({ provider_plugin_id: null })
  })

  it('preserves a missing plugin binding when editing unrelated fields', async () => {
    await mountDialog({ provider: { id: 'p', name: 'Original', provider_type: 'custom', provider_plugin_id: 'missing-relay' } as ProviderWithEndpointsSummary })
    expect(typeTrigger().textContent).toContain('missing-relay')
    await nameProvider()
    await submit('保存')
    expect(api.updateProvider.mock.calls[0]![1]).not.toHaveProperty('config')
  })
})

describe('ProviderFormDialog routing group assignment', () => {
  it('explains the creation scope and submits the selected routing group', async () => {
    await mountDialog({ routingGroupId: 'group-b', routingGroupName: '备用策略' })
    expect(document.body.textContent).toContain('备用策略')
    expect(document.body.textContent).toContain('其他策略分组中默认禁用')
    await nameProvider()
    await submit('创建')
    expect(api.createProvider).toHaveBeenCalledWith(expect.objectContaining({ name: 'New Provider', routing_group_id: 'group-b' }))
    expect(api.updateProvider).not.toHaveBeenCalled()
  })

  it('keeps creation without a group compatible with the existing API', async () => {
    await mountDialog()
    expect(document.body.textContent).not.toContain('其他策略分组中默认禁用')
    await nameProvider()
    await submit('创建')
    expect(api.createProvider).toHaveBeenCalledOnce()
    expect(api.createProvider.mock.calls[0]![0].routing_group_id).toBeUndefined()
  })

  it('does not change group membership when editing an existing provider', async () => {
    await mountDialog({
      routingGroupId: 'group-b', routingGroupName: '备用策略',
      provider: { id: 'existing-provider', name: 'Existing', provider_type: 'custom', provider_priority: 10, is_active: true } as ProviderWithEndpointsSummary,
    })
    expect(document.body.textContent).not.toContain('其他策略分组中默认禁用')
    await submit('保存')
    expect(api.updateProvider).toHaveBeenCalledWith('existing-provider', expect.objectContaining({ name: 'Existing' }))
    expect(api.updateProvider.mock.calls[0]![1]).not.toHaveProperty('routing_group_id')
    expect(api.createProvider).not.toHaveBeenCalled()
  })
})

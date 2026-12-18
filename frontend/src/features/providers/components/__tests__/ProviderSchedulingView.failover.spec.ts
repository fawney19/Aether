import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App, type ComponentPublicInstance } from 'vue'
import ProviderSchedulingView from '@/features/providers/components/ProviderSchedulingView.vue'
import type { RoutingModelPolicy } from '@/types/routing'
import { createEmptyModelPolicy, createEmptyRoutingGroupConfig, getModelScheduling, savePerModelRoutingConfig } from '@/features/routing/utils/routingPolicy'
import { createSchedulingPolicy, readSchedulingPolicies, writeSchedulingPolicies } from '@/features/routing/utils/schedulingPolicies'
import type { RoutingGroupRecord, RoutingGroupUpdateRequest } from '@/api/routingProfiles'

const routingApi = vi.hoisted(() => ({
  listRoutingGroups: vi.fn(),
  updateRoutingGroup: vi.fn(),
  createRoutingGroup: vi.fn(),
  deleteRoutingGroup: vi.fn(),
}))
const contextChange = vi.hoisted(() => vi.fn())
const toast = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }))
const globalModelsApi = vi.hoisted(() => ({ getGlobalModels: vi.fn() }))
const route = reactive({ name: 'ProviderManagement', query: { group: 'strategy-a' } })

vi.mock('@/api/routingProfiles', () => routingApi)
vi.mock('@/api/globalModels', () => globalModelsApi)
vi.mock('@/composables/useToast', () => ({ useToast: () => toast }))
vi.mock('vue-router', () => ({ useRoute: () => route, useRouter: () => ({ replace: vi.fn(), push: vi.fn() }), onBeforeRouteLeave: vi.fn(), onBeforeRouteUpdate: vi.fn() }))
vi.mock('@/features/providers/composables/useSchedulingProviderBalance', () => ({ provideSchedulingProviderBalance: vi.fn() }))
vi.mock('@/utils/logger', () => ({ log: { error: vi.fn(), warn: vi.fn() } }))
vi.mock('@/features/routing/components/RoutingPriorityPolicyEditor.vue', () => ({ default: { render: () => null } }))

const mounted: Array<{ app: App, root: HTMLElement }> = []
let workspaceInstance: ComponentPublicInstance & { updatePriorityPolicy: (policy: RoutingModelPolicy) => void }

function group(id: string): RoutingGroupRecord {
  return {
    id,
    name: id,
    enabled: true,
    is_system_default: false,
    sort_order: 0,
    config_json: createEmptyRoutingGroupConfig(),
    version: 1,
    created_at: 1,
    updated_at: 1,
  }
}

async function flush() {
  await nextTick()
  await new Promise(resolve => setTimeout(resolve, 0))
  await nextTick()
}

const settingsSelector = '[role="dialog"][aria-label="策略配置"]'

async function openSettings() {
  button(document.body, '策略配置').click()
  await flush()
  const dialog = element(document.body, settingsSelector)
  expect(button(dialog, '基础设置').getAttribute('aria-selected')).toBe('true')
  return dialog
}

async function selectSection(dialog: HTMLElement, label: '基础设置' | '高级设置' | '故障转移') {
  const tab = element<HTMLButtonElement>(dialog, `button[role="tab"][aria-label="${label}"]`)
  tab.click()
  await nextTick()
  expect(tab.getAttribute('aria-selected')).toBe('true')
}

function schedulingOption(root: HTMLElement, label: string) {
  return button(element(root, '[aria-label="策略调度配置"]'), label)
}

async function mountPage(groups = [group('strategy-a'), group('strategy-b')]) {
  routingApi.listRoutingGroups.mockResolvedValue({ items: groups, total: groups.length })
  routingApi.updateRoutingGroup.mockImplementation(async (id: string, payload: RoutingGroupUpdateRequest) => ({
    ...groups.find(entry => entry.id === id),
    ...payload,
    version: 2,
  }))
  const root = document.createElement('div')
  document.body.appendChild(root)
  const app = createApp(ProviderSchedulingView, { onContextChange: contextChange })
  workspaceInstance = app.mount(root) as typeof workspaceInstance
  mounted.push({ app, root })
  await flush()
  expect(document.querySelector(settingsSelector)).toBeNull()
  return openSettings()
}

function element<T extends HTMLElement>(root: HTMLElement, selector: string): T {
  const found = root.querySelector<T>(selector)
  if (!found) throw new Error(`Missing element: ${selector}`)
  return found
}

function button(root: HTMLElement, label: string): HTMLButtonElement {
  return element(root, `button[aria-label="${label}"]`)
}

async function input(root: HTMLElement, label: string, value: string) {
  const field = element<HTMLInputElement | HTMLTextAreaElement>(root, `[aria-label="${label}"]`)
  field.value = value
  field.dispatchEvent(new Event('input', { bubbles: true }))
  await nextTick()
}

async function editJson(root: HTMLElement, section: string, value: string) {
  button(root, `切到${section} JSON`).click()
  await nextTick()
  await input(root, `${section} JSON`, value)
}

beforeEach(() => {
  vi.clearAllMocks()
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  })
  globalModelsApi.getGlobalModels.mockResolvedValue({ models: [
    { id: 'id-a', name: 'model-a', display_name: '模型 A' },
    { id: 'id-b', name: 'model-b', display_name: '模型 B' },
  ] })
  route.name = 'ProviderManagement'
  route.query.group = 'strategy-a'
})

afterEach(() => {
  for (const { app, root } of mounted.splice(0)) {
    app.unmount()
    root.remove()
  }
  vi.unstubAllGlobals()
})

describe('ProviderSchedulingView failover persistence', () => {
  it('clears the unsaved indicator when the original global strategy and scope are restored', async () => {
    const root = await mountPage()
    const save = button(root, '保存调度')
    schedulingOption(root, '负载均衡').click()
    await selectSection(root, '高级设置')
    await selectSection(root, '基础设置')
    expect(schedulingOption(root, '负载均衡').getAttribute('aria-pressed')).toBe('true')
    expect(save.disabled).toBe(false)

    schedulingOption(root, '缓存亲和').click()
    await nextTick()
    expect(save.disabled).toBe(true)
    schedulingOption(root, '区分模型').click()
    await nextTick()
    schedulingOption(root, '全部模型').click()
    await nextTick()
    expect(save.disabled).toBe(true)

    await input(root, '分组倍率', '2')
    expect(save.disabled).toBe(false)
    expect(routingApi.updateRoutingGroup).not.toHaveBeenCalled()
  })

  it('enables Save for JSON-only edits and persists both sections together', async () => {
    const root = await mountPage()
    await selectSection(root, '故障转移')
    expect(button(root, '保存调度').disabled).toBe(true)
    await editJson(root, '成功转移规则', '[{"pattern":"(?i)capacity"}]')
    await editJson(root, '错误终止规则', '[{"status_codes":[400,413]}]')
    expect(button(root, '保存调度').disabled).toBe(false)
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledTimes(1)
    expect(routingApi.updateRoutingGroup.mock.calls[0][1].config_json.default_policy.failover_rules).toEqual({
      success_failover_patterns: [{ pattern: '(?i)capacity', status_codes: [] }],
      error_stop_patterns: [{ pattern: '', status_codes: [400, 413] }],
    })
    expect(toast.error).not.toHaveBeenCalled()
    expect(document.querySelector(settingsSelector)).toBeNull()
    expect(button(await openSettings(), '保存调度').disabled).toBe(true)
  })

  it('does not submit partial JSON drafts when either section is invalid', async () => {
    const root = await mountPage()
    await selectSection(root, '故障转移')
    await editJson(root, '成功转移规则', '[{"pattern":"capacity"}]')
    await editJson(root, '错误终止规则', '{')
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).not.toHaveBeenCalled()
    expect(document.querySelector(settingsSelector)).toBe(root)
    expect(root.querySelector('[role="alert"]')).not.toBeNull()
    await input(root, '错误终止规则 JSON', '[{"status_codes":[429]}]')
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledTimes(1)
    expect(routingApi.updateRoutingGroup.mock.calls[0][1].config_json.default_policy.failover_rules.success_failover_patterns).toHaveLength(1)
  })

  it('discards local rule drafts when navigating to another strategy', async () => {
    const first = await mountPage()
    await selectSection(first, '故障转移')
    await editJson(first, '成功转移规则', '[{"pattern":"only-strategy-a"}]')
    route.query.group = 'strategy-b'
    await flush()
    const root = document.querySelector<HTMLElement>(settingsSelector) ?? await openSettings()
    await selectSection(root, '故障转移')
    expect(root.querySelector('textarea[aria-label="成功转移规则 JSON"]')).toBeNull()
    expect(button(root, '保存调度').disabled).toBe(true)
    await input(root, '全局最大转移次数', '3')
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup.mock.calls[0][0]).toBe('strategy-b')
    expect(routingApi.updateRoutingGroup.mock.calls[0][1].config_json.default_policy.failover_rules.success_failover_patterns).toEqual([])
  })

  it('saves scoped scheduling and global failover edits together without a per-model save', async () => {
    const strategy = group('strategy-a')
    strategy.config_json = savePerModelRoutingConfig(strategy.config_json, 'model-a')
    const root = await mountPage([strategy])
    schedulingOption(root, '负载均衡').click()
    await nextTick()
    await selectSection(root, '故障转移')
    await input(root, '全局最大转移次数', '5')
    button(root, '添加错误终止规则').click()
    await nextTick()
    await input(root, '终止规则 1 状态码', '429')
    expect(button(root, '保存调度').disabled).toBe(false)
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledTimes(1)
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1].config_json
    expect(saved.default_policy.max_transfer_count).toBe(5)
    expect(saved.default_policy.failover_rules.error_stop_patterns).toEqual([{ pattern: '', status_codes: [429] }])
    expect(getModelScheduling(saved, 'model-a').scheduling_mode).toBe('load_balance')
    expect(toast.error).not.toHaveBeenCalled()
  })

  it('opens the picker on entering per-model mode and blocks saving until models are selected', async () => {
    const root = await mountPage()
    button(root, '区分模型').click()
    await flush()
    expect(button(root, '保存调度').disabled).toBe(true)
    expect(document.querySelector('[aria-label="全局模型选择列表"]')).not.toBeNull()
    element<HTMLInputElement>(document.body, 'input[aria-label="选择模型 model-a"]').click()
    await flush()
    element<HTMLInputElement>(document.body, 'input[aria-label="选择模型 model-a"]').click()
    await flush()
    expect(button(root, '保存调度').disabled).toBe(true)
    for (const model of ['model-a', 'model-b']) {
      element<HTMLInputElement>(document.body, `input[aria-label="选择模型 ${model}"]`).click()
      await nextTick()
    }
    button(document.body, '完成选择').click()
    await flush()
    schedulingOption(root, '负载均衡').click()
    await nextTick()
    expect(button(root, '保存调度').disabled).toBe(false)
    button(root, '保存调度').click()
    await flush()
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1].config_json
    expect(saved.model_policies.map((policy: { model: string }) => policy.model)).toEqual(['model-a', 'model-b'])
    expect(saved.rules).toHaveLength(1)
    expect(getModelScheduling(saved, 'model-a').scheduling_mode).toBe('load_balance')
    expect(getModelScheduling(saved, 'model-b').scheduling_mode).toBe('load_balance')
    expect(getModelScheduling(saved, 'other-model').scheduling_mode).toBe('cache_affinity')
    const reopened = await openSettings()
    expect(reopened.querySelectorAll('[aria-label^="选择调度配置 "]')).toHaveLength(1)
    expect(button(reopened, '保存调度').disabled).toBe(true)
  })

  it('drops an empty new rule on dismissal while keeping the previous draft', async () => {
    const root = await mountPage()
    schedulingOption(root, '固定顺序').click()
    await flush()
    button(root, '区分模型').click()
    await flush()
    button(document.body, '关闭模型选择').click()
    await flush()
    expect(button(root, '全部模型').getAttribute('aria-pressed')).toBe('true')
    expect(button(root, '固定顺序').getAttribute('aria-pressed')).toBe('true')
    expect(button(root, '保存调度').disabled).toBe(false)
    schedulingOption(root, '缓存亲和').click()
    await flush()
    expect(button(root, '保存调度').disabled).toBe(true)
  })

  it('cancels an empty additional rule without changing directory priorities', async () => {
    const strategy = group('strategy-a')
    strategy.config_json = savePerModelRoutingConfig(strategy.config_json, 'model-a')
    const root = await mountPage([strategy])
    button(root, '添加调度配置').click()
    await flush()
    button(document.body, '关闭模型选择').click()
    await flush()
    expect(button(root, '选择调度配置 1').getAttribute('aria-pressed')).toBe('true')
    expect(root.querySelectorAll('[aria-label^="选择调度配置 "]')).toHaveLength(1)
    expect(contextChange.mock.lastCall?.[0].providerModelIds).toEqual(['id-a'])
    expect(button(root, '保存调度').disabled).toBe(true)
  })

  it('opens the remaining models immediately when adding a rule', async () => {
    const strategy = group('strategy-a')
    strategy.config_json = savePerModelRoutingConfig(strategy.config_json, 'model-a')
    const root = await mountPage([strategy])
    expect(document.querySelector('[aria-label="全局模型选择列表"]')).toBeNull()
    button(root, '添加调度配置').click()
    await flush()
    const list = element(document.body, '[aria-label="全局模型选择列表"]')
    expect(list.querySelector('[aria-label="选择模型 model-a"]')).toBeNull()
    element<HTMLInputElement>(list, 'input[aria-label="选择模型 model-b"]').click()
    await nextTick()
    button(document.body, '完成选择').click()
    await flush()
    expect(button(root, '选择调度配置 2').getAttribute('aria-pressed')).toBe('true')
    expect(contextChange.mock.lastCall?.[0].providerModelIds).toEqual(['id-b'])
    expect(button(root, '保存调度').disabled).toBe(false)
  })

  it('edits the second rule directly and restores both rules after a scope round trip', async () => {
    const strategy = group('strategy-a')
    const first = { ...createSchedulingPolicy(strategy.config_json), models: ['model-a'] }
    const second = { ...createSchedulingPolicy(strategy.config_json), models: ['model-b'] }
    strategy.config_json = writeSchedulingPolicies(strategy.config_json, [first, second])
    const root = await mountPage([strategy])
    const row = (index: number) => element(root, `[aria-label="调度配置 ${index}"]`)
    expect(button(root, '选择调度配置 1').getAttribute('aria-pressed')).toBe('true')
    button(row(2), '固定顺序').click()
    await nextTick()
    expect(button(root, '选择调度配置 2').getAttribute('aria-pressed')).toBe('true')
    expect(contextChange.mock.lastCall?.[0].providerModelIds).toEqual(['id-b'])

    button(root, '全部模型').click()
    await nextTick()
    schedulingOption(root, '负载均衡').click()
    await nextTick()
    button(root, '区分模型').click()
    await flush()
    expect(document.querySelector('[aria-label="全局模型选择列表"]')).toBeNull()
    expect(button(row(1), '缓存亲和').getAttribute('aria-pressed')).toBe('true')
    expect(button(row(2), '固定顺序').getAttribute('aria-pressed')).toBe('true')
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1].config_json
    expect(getModelScheduling(saved, 'model-a').scheduling_mode).toBe('cache_affinity')
    expect(getModelScheduling(saved, 'model-b').scheduling_mode).toBe('fixed_order')
    expect(getModelScheduling(saved, 'other-model').scheduling_mode).toBe('cache_affinity')
  })

  it('keeps the policy clean and lets billing edits save when there are no active models', async () => {
    globalModelsApi.getGlobalModels.mockResolvedValue({ models: [] })
    const root = await mountPage()
    button(root, '区分模型').click()
    await flush()
    expect(root.textContent).toContain('暂无可选模型')
    expect(button(root, '保存调度').disabled).toBe(true)
    const refresh = button(root, '刷新')
    refresh.click()
    await flush()
    expect(globalModelsApi.getGlobalModels).toHaveBeenCalledTimes(2)
    expect(button(root, '保存调度').disabled).toBe(true)
    await input(root, '分组倍率', '2')
    expect(button(root, '保存调度').disabled).toBe(false)
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    expect(routingApi.updateRoutingGroup.mock.calls[0][1].config_json).toMatchObject({
      billing_multiplier: 2,
      default_policy: { scheduling_mode: 'cache_affinity' },
      model_policies: [],
      rules: [],
    })
  })

  it('saves one all-model configuration after switching from multiple model-specific configurations', async () => {
    const strategy = group('strategy-a')
    const first = { ...createSchedulingPolicy(strategy.config_json), models: ['model-a'], schedulingMode: 'fixed_order' as const }
    const second = { ...createSchedulingPolicy(strategy.config_json), models: ['model-b'], schedulingMode: 'load_balance' as const }
    strategy.config_json = writeSchedulingPolicies(strategy.config_json, [first, second])
    const root = await mountPage([strategy])
    expect(button(root, '区分模型').getAttribute('aria-pressed')).toBe('true')
    expect(root.querySelectorAll('[aria-label^="选择调度配置 "]')).toHaveLength(2)
    button(root, '全部模型').click()
    await flush()
    expect(root.querySelectorAll('[aria-label^="选择调度配置 "]')).toHaveLength(0)
    expect(root.querySelector('[role="group"][aria-label="调度策略"]')).not.toBeNull()
    expect(root.querySelector('[aria-label="添加调度配置"]')).toBeNull()
    expect(button(root, '保存调度').disabled).toBe(false)
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1].config_json
    expect(readSchedulingPolicies(saved)).toHaveLength(1)
    expect(readSchedulingPolicies(saved)[0]).toMatchObject({ scope: 'all', models: [], schedulingMode: 'fixed_order' })
    expect(saved.rules).toEqual([])
    expect(saved.model_policies.map((policy: { model: string }) => policy.model)).toEqual(['*'])
    expect(getModelScheduling(saved, 'model-b').scheduling_mode).toBe('fixed_order')
    expect(getModelScheduling(saved, 'future-model').scheduling_mode).toBe('fixed_order')
    expect(button(await openSettings(), '保存调度').disabled).toBe(true)
    expect(toast.error).not.toHaveBeenCalled()
  })
})

describe('ProviderSchedulingView settings dialog drafts', () => {
  it.each([undefined, true])('loads strict format conversion (%s) and saves the toggled group policy', async (initial) => {
    const strategy = group('strategy-a')
    if (initial === undefined) {
      Reflect.deleteProperty(strategy.config_json.default_policy, 'strict_format_conversion')
    } else {
      strategy.config_json.default_policy.strict_format_conversion = initial
    }
    const root = await mountPage([strategy])
    await selectSection(root, '高级设置')
    const toggle = element<HTMLButtonElement>(root, '[role="switch"][aria-label="格式转换严谨模式"]')
    expect(toggle.getAttribute('aria-checked')).toBe(String(initial === true))
    toggle.click()
    await flush()
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    expect(routingApi.updateRoutingGroup.mock.calls[0][1].config_json.default_policy.strict_format_conversion).toBe(!initial)
    const reopened = await openSettings()
    await selectSection(reopened, '高级设置')
    expect(button(reopened, '格式转换严谨模式').getAttribute('aria-checked')).toBe(String(!initial))
  })

  it('preserves and saves drafts across all three settings tabs', async () => {
    const root = await mountPage()
    await input(root, '策略名称', '跨页编辑')
    await selectSection(root, '故障转移')
    await editJson(root, '成功转移规则', '[{"pattern":"keep-after-switch"}]')
    await selectSection(root, '高级设置')
    const toggle = button(root, '格式转换严谨模式')
    const nextValue = toggle.getAttribute('aria-checked') !== 'true'
    toggle.click()
    await nextTick()
    await selectSection(root, '故障转移')
    expect(element<HTMLTextAreaElement>(root, '[aria-label="成功转移规则 JSON"]').value).toContain('keep-after-switch')
    await selectSection(root, '基础设置')
    expect(element<HTMLInputElement>(root, '[aria-label="策略名称"]').value).toBe('跨页编辑')
    expect(routingApi.updateRoutingGroup).not.toHaveBeenCalled()
    expect(button(root, '保存调度').disabled).toBe(false)
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1]
    expect(saved.name).toBe('跨页编辑')
    expect(saved.config_json.default_policy.strict_format_conversion).toBe(nextValue)
    expect(saved.config_json.default_policy.failover_rules.success_failover_patterns[0].pattern).toBe('keep-after-switch')
  })

  it('reveals invalid failover JSON on save without changing advanced settings or dropping the draft', async () => {
    const root = await mountPage()
    await selectSection(root, '故障转移')
    await editJson(root, '错误终止规则', '{')
    await selectSection(root, '高级设置')
    expect(button(root, '故障转移').getAttribute('aria-selected')).toBe('false')
    button(root, '保存调度').click()
    await flush()
    expect(button(root, '故障转移').getAttribute('aria-selected')).toBe('true')
    expect(button(root, '高级设置').getAttribute('aria-selected')).toBe('false')
    expect(document.querySelector(settingsSelector)).toBe(root)
    expect(root.querySelector('[role="alert"]')).not.toBeNull()
    expect(element<HTMLTextAreaElement>(root, '[aria-label="错误终止规则 JSON"]').value).toBe('{')
    expect(routingApi.updateRoutingGroup).not.toHaveBeenCalled()
  })
})

describe('ProviderSchedulingView top-level scheduling selection', () => {
  it('saves directory priorities for the selected model after closing settings', async () => {
    const strategy = group('strategy-a')
    const first = { ...createSchedulingPolicy(strategy.config_json), models: ['model-a'] }
    const second = { ...createSchedulingPolicy(strategy.config_json), models: ['model-b'] }
    strategy.config_json = writeSchedulingPolicies(strategy.config_json, [first, second])
    const settings = await mountPage([strategy])
    button(settings, '选择调度配置 2').click()
    await flush()
    button(settings, '关闭').click()
    await flush()
    expect(document.querySelector(settingsSelector)).toBeNull()
    expect(contextChange.mock.lastCall?.[0].providerModelIds).toEqual(['id-b'])
    workspaceInstance.updatePriorityPolicy({ ...second.policy, provider_priority_overrides: { 'provider-b': 7 } })
    await flush()
    expect(routingApi.updateRoutingGroup).not.toHaveBeenCalled()
    button(document.body, '保存修改').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    const saved = readSchedulingPolicies(routingApi.updateRoutingGroup.mock.calls[0][1].config_json)
    expect(saved[0].policy.provider_priority_overrides).not.toHaveProperty('provider-b')
    expect(saved[1].policy.provider_priority_overrides).toEqual({ 'provider-b': 7 })
    expect(document.querySelector(settingsSelector)).toBeNull()
  })

  it.each(['selected', 'all'] as const)('keeps the second %s configuration selected after saving its directory priority', async (scope) => {
    const strategy = group('strategy-a')
    const first = { ...createSchedulingPolicy(strategy.config_json), models: ['model-a'] }
    const second = { ...createSchedulingPolicy(strategy.config_json, scope), models: scope === 'selected' ? ['model-b'] : [] }
    strategy.config_json = writeSchedulingPolicies(strategy.config_json, [first, second])
    const root = await mountPage([strategy])
    button(root, '选择调度配置 2').click()
    await flush()
    workspaceInstance.updatePriorityPolicy({ ...second.policy, provider_priority_overrides: { 'provider-b': 7 } })
    await flush()
    button(root, '保存调度').click()
    await flush()
    expect(routingApi.updateRoutingGroup).toHaveBeenCalledOnce()
    const reopened = await openSettings()
    expect(button(reopened, '选择调度配置 2').getAttribute('aria-pressed')).toBe('true')
    expect(contextChange.mock.lastCall?.[0].activePolicy).toMatchObject({
      scope,
      modelNames: second.models,
      policy: { provider_priority_overrides: { 'provider-b': 7 } },
    })
    expect(contextChange.mock.lastCall?.[0].providerModelIds).toEqual(scope === 'selected' ? ['id-b'] : undefined)
    expect(button(reopened, '保存调度').disabled).toBe(true)
  })

  it('emits all selected model IDs and applies directory priorities to the whole selection', async () => {
    const strategy = group('strategy-a')
    strategy.config_json = writeSchedulingPolicies(strategy.config_json, [{ ...createSchedulingPolicy(strategy.config_json), models: ['model-a', 'model-b'] }])
    const root = await mountPage([strategy])
    const context = contextChange.mock.lastCall?.[0]
    expect(context.providerModelIds).toEqual(['id-a', 'id-b'])
    expect(context.activePolicy.modelNames).toEqual(['model-a', 'model-b'])
    expect(context.priorityMode).toBe('provider')
    workspaceInstance.updatePriorityPolicy({ ...createEmptyModelPolicy('*'), provider_priority_overrides: { 'provider-a': 8 } })
    await flush()
    button(root, '保存调度').click()
    await flush()
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1].config_json
    expect(saved.model_policies.map((policy: RoutingModelPolicy) => policy.provider_priority_overrides)).toEqual([{ 'provider-a': 8 }, { 'provider-a': 8 }])
  })

  it('loads and saves legacy Key configuration as provider scheduling without remotely saving on open', async () => {
    const strategy = group('strategy-a')
    const selected = { ...createSchedulingPolicy(strategy.config_json), models: ['model-a'], policy: { ...createEmptyModelPolicy('*'), key_priority_overrides: { legacyKey: 4 }, provider_priority_overrides: { 'provider-a': 2 } } }
    strategy.config_json = writeSchedulingPolicies(strategy.config_json, [selected])
    strategy.config_json.default_policy.priority_mode = 'global_key'
    for (const rule of strategy.config_json.rules) {
      for (const action of rule.actions) {
        if (action && typeof action === 'object' && 'type' in action && action.type === 'set_scheduling') Object.assign(action, { priority_mode: 'global_key' })
      }
    }
    const root = await mountPage([strategy])
    expect(routingApi.updateRoutingGroup).not.toHaveBeenCalled()
    expect(button(root, '保存调度').disabled).toBe(true)
    expect(contextChange.mock.lastCall?.[0].priorityMode).toBe('provider')
    expect(contextChange.mock.lastCall?.[0].config.default_policy.priority_mode).toBe('provider')
    expect(getModelScheduling(contextChange.mock.lastCall?.[0].config, 'model-a').priority_mode).toBe('provider')
    expect(root.querySelector('[aria-label="Key 优先级排序"]')).toBeNull()
    await selectSection(root, '故障转移')
    await input(root, '全局最大转移次数', '3')
    button(root, '保存调度').click()
    await flush()
    const saved = routingApi.updateRoutingGroup.mock.calls[0][1].config_json
    expect(saved.default_policy.priority_mode).toBe('provider')
    expect(getModelScheduling(saved, 'model-a').priority_mode).toBe('provider')
    expect(saved.model_policies[0].key_priority_overrides).toEqual({ legacyKey: 4 })
    expect(saved.model_policies[0].provider_priority_overrides).toEqual({ 'provider-a': 2 })
  })

  it('keeps the expanded provider configuration without a Key sorting surface', async () => {
    const root = await mountPage()
    expect(root.querySelector('[aria-label="Key 优先级排序"]')).toBeNull()
    expect(contextChange.mock.lastCall?.[0].priorityMode).toBe('provider')
    expect(contextChange.mock.lastCall?.[0].activePolicy.priorityMode).toBe('provider')
    expect(contextChange.mock.lastCall?.[0].providerModelIds).toBeUndefined()
    expect(button(root, '基础设置').getAttribute('aria-selected')).toBe('true')
    expect(root.querySelector('[aria-label="策略调度配置"]')).not.toBeNull()
    const combined = element(root, '[aria-label="策略分组与调度配置"]')
    const activeTab = element(document.body, '[role="tablist"][aria-label="策略分组"] [role="tab"][aria-selected="true"]')
    const panel = element(document.body, '#provider-group-panel[role="tabpanel"]')
    expect(panel.getAttribute('aria-labelledby')).toBe(activeTab.id)
    expect(panel.contains(combined)).toBe(false)
    expect(combined.contains(element(root, '[aria-label="策略调度配置"]'))).toBe(true)
    expect(combined.querySelector('h3')?.textContent?.trim()).not.toBe('调度配置')
    expect(root.querySelector('[aria-label="Key 优先级排序"]')).toBeNull()
  })
})

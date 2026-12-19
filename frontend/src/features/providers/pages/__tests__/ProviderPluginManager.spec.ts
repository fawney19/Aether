import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { translate } from '@/i18n'
import ProviderPluginManager from '../ProviderPluginManager.vue'

const api = vi.hoisted(() => ({
  activateProviderPlugin: vi.fn(),
  getPluginImpact: vi.fn(),
  getPluginVersion: vi.fn(),
  installProviderPlugin: vi.fn(),
  uninstallProviderPlugin: vi.fn(),
  uninstallProviderPluginVersion: vi.fn(),
  listProviderPlugins: vi.fn(),
  getPluginCatalog: vi.fn(),
  addPluginRepository: vi.fn(),
  listPluginRepositories: vi.fn(),
}))
vi.mock('@/api/providerPlugins', () => api)
const auth = vi.hoisted(() => ({
  canOperateAdmin: true,
  user: { id: 'admin', provider_plugins_configured: undefined as boolean | undefined },
}))
vi.mock('@/stores/auth', () => ({ useAuthStore: () => auth }))
const { confirm, confirmDanger } = vi.hoisted(() => ({ confirm: vi.fn(), confirmDanger: vi.fn() }))
vi.mock('@/composables/useConfirm', () => ({ useConfirm: () => ({ confirm, confirmDanger }) }))

const installed = {
  id: 'codex',
  active_version: '1.0.0',
  versions: ['1.0.0', '1.1.0-preview'].map(version => ({ version, formats: ['openai:responses'] })),
}

let app: App<Element>
let root: HTMLDivElement

async function settle() {
  await Promise.resolve()
  await nextTick()
  await Promise.resolve()
  await nextTick()
}

async function mountPage() {
  root = document.createElement('div')
  document.body.appendChild(root)
  app = createApp(ProviderPluginManager)
  app.mount(root)
  await settle()
}

function button(text: string, container: ParentNode = document.body): HTMLButtonElement {
  const match = Array.from(container.querySelectorAll('button')).find(b => b.textContent?.trim() === text
    || b.getAttribute('aria-label') === text || b.getAttribute('title') === text)
  if (!match) throw new Error(`Missing button: ${text}`)
  return match
}

async function openAddMenu() {
  const trigger = button(translate('ui.add'))
  trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
  await settle()
  const menu = document.querySelector<HTMLElement>('[role="menu"]')
  if (!menu) throw new Error('Missing plugin menu')
  return menu
}

async function chooseAddAction(label: string) {
  const menu = await openAddMenu()
  const item = Array.from(menu.querySelectorAll<HTMLElement>('[role="menuitem"]'))
    .find(item => item.textContent?.trim() === label)
  if (!item) throw new Error(`Missing menu item: ${label}`)
  item.click()
  await settle()
}

async function manageVersions() {
  button(translate('plugins.manageVersions'), activePanel()).click()
  await settle()
}

async function pluginDialog(name: string) {
  button(name, activePanel()).click()
  await settle()
  const dialog = document.querySelector<HTMLElement>('[role="dialog"]')
  if (!dialog) throw new Error('Missing plugin details dialog')
  return dialog
}

async function closeDetails() {
  button(translate('ui.close'), document.querySelector('[role="dialog"]')!).click()
  await settle()
}

function versionRow(version: string) {
  const row = Array.from(document.querySelectorAll('[role="dialog"] tbody tr')).find(r => r.textContent?.includes(version))
  if (!row) throw new Error(`Missing version row: ${version}`)
  return row
}

function tab(name: string): HTMLElement {
  const item = Array.from(root.querySelectorAll<HTMLElement>('[role="tab"]')).find(el => el.textContent?.trim() === name)
  if (!item) throw new Error(`Missing tab: ${name}`)
  return item
}

function activePanel() {
  const id = root.querySelector('[role="tab"][aria-selected="true"]')?.getAttribute('aria-controls')
  const panel = id && document.getElementById(id)
  if (!panel || panel.getAttribute('role') !== 'tabpanel') throw new Error('Missing selected tab panel')
  return panel
}

async function openMine() {
  tab('我的').click()
  await settle()
}

async function openCustom() {
  button('自定义', activePanel()).click()
  await settle()
}

function searchBox() {
  const input = root.querySelector<HTMLInputElement>('input[type="search"]')
  if (!input) throw new Error('Missing plugin search box')
  return input
}

async function search(value: string) {
  const input = searchBox()
  input.value = value
  input.dispatchEvent(new Event('input', { bubbles: true }))
  await settle()
}

beforeEach(() => {
  vi.resetAllMocks()
  auth.canOperateAdmin = true
  auth.user.provider_plugins_configured = undefined
  api.getPluginImpact.mockResolvedValue([])
  api.listProviderPlugins.mockResolvedValue([installed])
  api.getPluginCatalog.mockResolvedValue({ plugins: [] })
  api.listPluginRepositories.mockResolvedValue([])
})

afterEach(() => {
  app?.unmount()
  root?.remove()
})

describe('provider plugin manager page', () => {
  it('skips automatic host requests when unconfigured and retries on demand', async () => {
    auth.user.provider_plugins_configured = false
    await mountPage()
    expect(api.listProviderPlugins).not.toHaveBeenCalled()
    expect(api.getPluginCatalog).not.toHaveBeenCalled()
    expect(root.textContent).toContain(translate('plugins.hostNotConfigured'))
    button(translate('plugins.refresh')).click()
    await settle()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(1)
    expect(api.getPluginCatalog).toHaveBeenCalledTimes(1)
    expect(root.textContent).not.toContain(translate('plugins.hostNotConfigured'))
  })

  it('keeps plugin details available to an auditor without allowing changes', async () => {
    auth.canOperateAdmin = false
    await mountPage()
    expect(Array.from(root.querySelectorAll('button')).some(item =>
      item.textContent?.trim() === translate('ui.add'))).toBe(false)
    await openMine()
    await manageVersions()
    const activate = button('切换到此版本', versionRow('1.1.0-preview'))
    expect(activate.disabled).toBe(true)
    activate.click()
    await settle()
    expect(api.activateProviderPlugin).not.toHaveBeenCalled()
  })

  it('loads installed versions on mount and activates a release in its own row', async () => {
    await mountPage()
    await openMine()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(1)
    await manageVersions()
    expect(versionRow('1.0.0').textContent).toContain('1.0.0')
    api.listProviderPlugins.mockResolvedValue([{ ...installed, active_version: '1.1.0-preview' }])
    button('切换到此版本', versionRow('1.1.0-preview')).click()
    await settle()
    expect(api.activateProviderPlugin).toHaveBeenCalledWith('codex', '1.1.0-preview')
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
    expect(button('切换到此版本', versionRow('1.0.0'))).toBeDefined()
  })

  it('lists bound providers before a version switch and respects cancellation', async () => {
    api.getPluginImpact.mockResolvedValue([
      { id: 'a', name: 'Service A', is_active: true },
      { id: 'b', name: 'Service B', is_active: false },
    ])
    confirm.mockResolvedValueOnce(false)
    await mountPage()
    await openMine()
    await manageVersions()
    button('切换到此版本', versionRow('1.1.0-preview')).click()
    await settle()
    expect(api.getPluginImpact).toHaveBeenCalledWith('codex')
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({
      message: expect.stringContaining('Service A, Service B'),
    }))
    expect(api.activateProviderPlugin).not.toHaveBeenCalled()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(1)
  })

  it('loads a signed introduction only for the selected version', async () => {
    api.listProviderPlugins.mockResolvedValue([{ ...installed,
      versions: installed.versions.map(v => ({ ...v, metadata_verified: true })),
    }])
    api.getPluginVersion.mockImplementation(async (_: string, version: string) => ({
      version, formats: ['openai:responses'], metadata_verified: true, introduction: `Details for ${  version}`,
    }))
    await mountPage()
    await openMine()
    expect(api.getPluginVersion).not.toHaveBeenCalled()
    await manageVersions()
    expect(api.getPluginVersion).toHaveBeenCalledWith('codex', '1.0.0', undefined)
    const panel = document.querySelector('[role="dialog"]')!
    expect(panel.textContent).toContain('Details for 1.0.0')
    button('1.1.0-preview', versionRow('1.1.0-preview')).click()
    await settle()
    expect(panel.textContent).toContain('Details for 1.1.0-preview')
    expect(panel.textContent).not.toContain('Details for 1.0.0')
    expect(panel.textContent).toContain('版本验签通过')
  })

  it('installs a staged version through the install dialog', async () => {
    await mountPage()
    await chooseAddAction(translate('plugins.installStaged'))
    const form = document.body.querySelector('form')!
    for (const [placeholder, value] of [['codex', 'codex'], ['1.0.0', '2.0.0']]) {
      const input = form.querySelector<HTMLInputElement>(`input[placeholder="${placeholder}"]`)!
      input.value = value
      input.dispatchEvent(new Event('input', { bubbles: true }))
    }
    await settle()
    button('安装已暂存的版本').click()
    await settle()
    expect(tab('我的').getAttribute('aria-selected')).toBe('true')
    expect(api.installProviderPlugin).toHaveBeenCalledWith('codex', '2.0.0')
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
  })

  it('discovers available releases and installs a new version without activating it', async () => {
    api.getPluginCatalog.mockResolvedValue({ plugins: ['1.0.0', '2.0.0'].map(version => ({
      id: 'codex', name: 'Codex', version, formats: ['openai:responses'],
    })) })
    await mountPage()
    expect(tab('发现').getAttribute('aria-selected')).toBe('true')
    expect(api.getPluginCatalog).toHaveBeenCalledTimes(1)
    expect(document.body.querySelector('[role="dialog"]')).toBeNull()
    await openCustom()
    expect(activePanel().querySelectorAll('li button[aria-haspopup="dialog"]')).toHaveLength(1)
    api.listProviderPlugins.mockResolvedValue([{ ...installed, versions: [
      ...installed.versions, { version: '2.0.0', formats: ['openai:responses'] },
    ] }])
    await pluginDialog('Codex')
    expect(api.installProviderPlugin).not.toHaveBeenCalled()
    button('安装插件', versionRow('2.0.0')).click()
    await settle()
    expect(api.installProviderPlugin).toHaveBeenCalledWith('codex', '2.0.0', 'registry')
    expect(api.activateProviderPlugin).not.toHaveBeenCalled()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
    await closeDetails()
    await openMine()
    await manageVersions()
    expect(button('切换到此版本', versionRow('2.0.0'))).toBeDefined()
  })

  it('keeps a separate search for the catalog and for installed plugins', async () => {
    api.getPluginCatalog.mockResolvedValue({ plugins: [
      { id: 'codex', source: 'official', name: 'Codex', version: '1.0.0', formats: ['openai:responses'] },
      { id: 'gemini', source: 'official', name: 'Gemini Proxy', version: '2.0.0', formats: ['gemini:generate_content'] },
    ] })
    await mountPage()
    expect(searchBox().placeholder).toBe(translate('plugins.searchCatalog'))
    await search('gEmInI')
    expect(activePanel().textContent).toContain('Gemini Proxy')
    expect(activePanel().textContent).not.toContain('Codex')

    await openMine()
    expect(tab('我的').getAttribute('aria-selected')).toBe('true')
    expect(searchBox().placeholder).toBe(translate('plugins.searchInstalled'))
    expect(searchBox().value).toBe('')
    expect(activePanel().textContent).toContain('Codex')
    await search('gemini')
    expect(activePanel().querySelector('article')).toBeNull()
    expect(activePanel().textContent).not.toContain('Gemini Proxy')
    await search('code')
    expect(activePanel().textContent).toContain('Codex')

    tab('发现').click()
    await settle()
    expect(searchBox().value).toBe('gEmInI')
    await openMine()
    expect(searchBox().value).toBe('code')
  })

  it('keeps a conflicting custom installation out of the official details', async () => {
    const official = { id: 'codex', name: 'Reviewed Codex', version: '2.0.0', source: 'official',
      repository: 'https://github.com/example/reviewed', latest: true, formats: ['openai:responses'] }
    const custom = { ...official, name: 'Custom Codex', source: 'github', repository: 'https://github.com/example/custom', certified: true }
    api.getPluginCatalog.mockResolvedValue({ plugins: [custom, official] })
    api.listProviderPlugins.mockResolvedValue([{ ...installed, active_version: '2.0.0',
      versions: [{ ...custom, version: '2.0.0' }] }])
    await mountPage()
    const panel = activePanel()
    expect(panel.textContent).toContain('官方收录来源')
    expect(panel.textContent).toContain('Reviewed Codex')
    expect(panel.textContent).not.toContain('Custom Codex')
    expect(panel.textContent).not.toContain('已安装')
    const dialog = await pluginDialog('Reviewed Codex')
    expect(dialog.textContent).toContain('其他来源')
    expect(dialog.textContent).not.toContain('卸载')
    expect(versionRow('2.0.0').querySelector('button:not(:disabled)')).toBeNull()
    expect(api.installProviderPlugin).not.toHaveBeenCalled()
    await closeDetails()
    await openCustom()
    expect(panel.textContent).toContain('Custom Codex')
    expect(panel.textContent).toContain('已安装')
    expect(panel.textContent).not.toContain('官方收录来源')
    await openMine()
    expect(activePanel().textContent).toContain('Custom Codex')
    expect(activePanel().textContent).not.toContain('Reviewed Codex')
  })

  it('links to catalog submissions from the Add menu', async () => {
    await mountPage()
    const menu = await openAddMenu()
    expect(menu.querySelector('a')?.getAttribute('href')).toBe('https://github.com/fawney19/Aether/tree/main/plugins/catalog')
  })

  it('shows an official update only for versions installed from the same reviewed repository', async () => {
    const release = { id: 'codex', name: 'Codex', version: '2.0.0', source: 'official',
      repository: 'https://github.com/example/codex', formats: ['openai:responses'], latest: true }
    api.getPluginCatalog.mockResolvedValue({ plugins: [release] })
    api.listProviderPlugins.mockResolvedValue([{ ...installed, versions: [{ ...release, version: '1.0.0' }] }])
    await mountPage()
    api.listProviderPlugins.mockResolvedValue([{ ...installed, versions: [{ ...release }] }])
    expect(activePanel().textContent).toContain('安装更新')
    await pluginDialog('Codex')
    button('安装插件', versionRow('2.0.0')).click()
    await settle()
    expect(api.installProviderPlugin).toHaveBeenCalledWith('codex', '2.0.0', 'official')
    expect(api.activateProviderPlugin).not.toHaveBeenCalled()
    expect(activePanel().textContent).toContain('已安装')
  })

  it('adds a GitHub source, refreshes the catalog and installs a newer release on request', async () => {
    const url = 'https://github.com/example/codex'
    const release = { id: 'codex', source: 'github', repository: url, formats: ['openai:responses'] }
    api.listPluginRepositories.mockResolvedValue([{ id: 'other', url: 'https://github.com/example/other' }])
    await mountPage()
    await openMine()
    await chooseAddAction(translate('plugins.addCustom'))
    expect(document.body.textContent).toContain('https://github.com/example/other')
    const form = document.body.querySelector<HTMLFormElement>('[role="dialog"] form')!
    const input = form.querySelector<HTMLInputElement>('input[type="url"]')!
    input.value = url
    input.dispatchEvent(new Event('input', { bubbles: true }))
    api.addPluginRepository.mockRejectedValueOnce(new Error('仓库无法访问'))
    form.dispatchEvent(new Event('submit', { bubbles: true }))
    await settle()
    expect(form.querySelector('[role="alert"]')?.textContent).toContain('仓库无法访问')
    api.getPluginCatalog.mockResolvedValue({ plugins: [
      { ...release, version: '1.2.0', latest: true }, { ...release, version: '0.9.0' },
    ], warnings: ['Additional repository unavailable'] })
    form.dispatchEvent(new Event('submit', { bubbles: true }))
    await settle()
    expect(api.addPluginRepository).toHaveBeenCalledWith(url)
    expect(activePanel().textContent).toContain('Additional repository unavailable')
    expect(activePanel().textContent).toContain('安装更新')
    const dialog = await pluginDialog('codex')
    expect(dialog.querySelector('a')?.href).toBe(url)
    expect(versionRow('0.9.0')).toBeDefined()
    button('安装插件', versionRow('1.2.0')).click()
    await settle()
    expect(api.installProviderPlugin).toHaveBeenCalledWith('codex', '1.2.0', 'github')
    expect(api.activateProviderPlugin).not.toHaveBeenCalled()
  })

  it.each([
    ['not_found', '官方插件目录尚未发布'],
    ['unavailable', '暂时无法加载官方插件目录，请稍后刷新'],
    ['partial', '部分官方插件的版本信息加载失败，请稍后刷新'],
    ['ready', '当前平台暂无官方收录的插件'],
  ])('shows one relevant official catalog state for %s', async (status, label) => {
    api.getPluginCatalog.mockResolvedValue({
      plugins: [{ id: 'echo-demo', version: '1.0.0', formats: ['openai:chat'] }],
      warnings: ['Official catalog: internal detail'],
      official_status: status,
    })
    await mountPage()
    expect(activePanel().querySelector('[role="status"]')?.textContent?.trim()).toBe(label)
    expect(activePanel().textContent).not.toContain('internal detail')
    await openCustom()
    expect(activePanel().textContent).toContain('echo-demo')
    expect(activePanel().textContent).not.toContain(label)
    expect(activePanel().textContent).not.toContain('internal detail')
  })

  it('does not call the newest GitHub release an update if a newer version is already installed', async () => {
    api.getPluginCatalog.mockResolvedValue({ plugins: [
      { id: 'codex', source: 'github', version: '0.9.0', latest: true, formats: ['openai:responses'] },
    ] })
    await mountPage()
    await openCustom()
    expect(activePanel().textContent).not.toContain('安装更新')
    await pluginDialog('codex')
    expect(button('安装插件', versionRow('0.9.0')).disabled).toBe(false)
  })

  it('requires confirmation before removing the selected version', async () => {
    await mountPage()
    await openMine()
    await manageVersions()
    const uninstall = button('卸载此版本', versionRow('1.0.0'))
    confirmDanger.mockResolvedValueOnce(false)
    uninstall.click()
    await settle()
    expect(api.uninstallProviderPluginVersion).not.toHaveBeenCalled()
    confirmDanger.mockResolvedValueOnce(true)
    uninstall.click()
    await settle()
    expect(api.uninstallProviderPluginVersion).toHaveBeenCalledWith('codex', '1.0.0')
    expect(api.uninstallProviderPlugin).not.toHaveBeenCalled()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
  })

  it('uninstalls all versions from the card after confirmation and offers installation again', async () => {
    api.getPluginCatalog.mockResolvedValue({ plugins: [{ id: 'codex', version: '1.0.0', formats: ['openai:responses'] }] })
    await mountPage()
    await openMine()
    const uninstall = button('卸载', activePanel())
    confirmDanger.mockResolvedValueOnce(false)
    uninstall.click()
    await settle()
    expect(confirmDanger).toHaveBeenCalledWith(expect.stringContaining('全部 2 个'), '卸载插件', '卸载')
    expect(api.uninstallProviderPlugin).not.toHaveBeenCalled()
    api.listProviderPlugins.mockResolvedValue([])
    confirmDanger.mockResolvedValueOnce(true)
    uninstall.click()
    await settle()
    expect(api.uninstallProviderPlugin).toHaveBeenCalledWith('codex')
    expect(api.uninstallProviderPluginVersion).not.toHaveBeenCalled()
    expect(activePanel().querySelector('article')).toBeNull()
    tab('发现').click()
    await settle()
    await openCustom()
    await pluginDialog('codex')
    expect(button('安装插件', versionRow('1.0.0')).disabled).toBe(false)
  })

  it('retains the installed versions when uninstall is blocked', async () => {
    api.uninstallProviderPlugin.mockRejectedValueOnce(new Error('请先解除供应商绑定'))
    await mountPage()
    await openMine()
    confirmDanger.mockResolvedValueOnce(true)
    button('卸载', activePanel()).click()
    await settle()
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('请先解除供应商绑定')
    expect(activePanel().textContent).toContain('Codex')
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(1)
  })

  it('shows the list failure, then recovers to an empty registry on retry', async () => {
    api.listProviderPlugins.mockRejectedValueOnce(new Error('宿主连接失败')).mockResolvedValue([])
    await mountPage()
    await openMine()
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('宿主连接失败')
    button('刷新插件列表').click()
    await settle()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
    expect(root.querySelector('[role="alert"]')).toBeNull()
    expect(root.textContent).toContain('暂无已安装的插件')
  })

  it('shows a single localized host error on either tab and retries both requests from the alert', async () => {
    const failure = { response: { status: 502, data: { detail: 'Provider plugin host is unreachable' } } }
    api.listProviderPlugins.mockRejectedValueOnce(failure)
    api.getPluginCatalog.mockRejectedValueOnce(failure)
    await mountPage()
    expect(root.querySelectorAll('[role="alert"]')).toHaveLength(1)
    expect(root.querySelector('[role="alert"] p')?.textContent).toBe(translate('plugins.hostUnreachable'))
    expect(root.querySelectorAll('[role="alert"] p')).toHaveLength(1)
    expect(activePanel().querySelector('[role="status"]')).toBeNull()

    await openMine()
    const alert = root.querySelector('[role="alert"]')!
    expect(alert.textContent).toContain(translate('plugins.hostUnreachable'))
    button(translate('plugins.refresh'), alert).click()
    await settle()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
    expect(api.getPluginCatalog).toHaveBeenCalledTimes(2)
    expect(root.querySelector('[role="alert"]')).toBeNull()
    expect(activePanel().textContent).toContain('Codex')
  })

  it('keeps a catalog failure on Discover when the installed list is available', async () => {
    api.getPluginCatalog.mockRejectedValueOnce(new Error('目录请求超时'))
    await mountPage()
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('目录请求超时')
    await openMine()
    expect(root.querySelector('[role="alert"]')).toBeNull()
    expect(activePanel().textContent).toContain('Codex')
  })

  it('drops unavailable catalog releases from installed details after a failed refresh', async () => {
    api.getPluginCatalog.mockResolvedValueOnce({ plugins: [
      { id: 'codex', source: 'registry', version: '2.0.0', formats: ['openai:responses'] },
    ] }).mockRejectedValueOnce(new Error('目录请求超时'))
    await mountPage()
    await openMine()
    await manageVersions()
    expect(button(translate('plugins.add'), versionRow('2.0.0')).disabled).toBe(false)
    await closeDetails()

    button(translate('plugins.refresh')).click()
    await settle()
    await manageVersions()
    expect(document.querySelector('[role="dialog"] tbody')?.textContent).not.toContain('2.0.0')
    expect(button(translate('plugins.uninstall'), versionRow('1.0.0')).disabled).toBe(false)
  })

  it('allows retrying the installed list without restarting a pending catalog request', async () => {
    let finish!: (catalog: { plugins: [] }) => void
    api.getPluginCatalog.mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
    api.listProviderPlugins.mockRejectedValueOnce(new Error('服务超时'))
    await mountPage()
    await openMine()
    const retry = button(translate('plugins.refresh'), root.querySelector('[role="alert"]')!)
    expect(retry.disabled).toBe(false)
    retry.click()
    await settle()
    expect(api.listProviderPlugins).toHaveBeenCalledTimes(2)
    expect(api.getPluginCatalog).toHaveBeenCalledTimes(1)
    expect(activePanel().textContent).toContain('Codex')
    finish({ plugins: [] })
    await settle()
  })

  it('prevents installing an old catalog entry while refreshing and drops it on failure', async () => {
    let fail!: (reason: Error) => void
    api.getPluginCatalog.mockResolvedValueOnce({ plugins: [
      { id: 'codex', source: 'registry', version: '2.0.0', formats: ['openai:responses'] },
    ] }).mockReturnValueOnce(new Promise((_, reject) => { fail = reject }))
    await mountPage()
    await openMine()
    button(translate('plugins.refresh')).click()
    await settle()
    await manageVersions()
    expect(button(translate('plugins.add'), versionRow('2.0.0')).disabled).toBe(true)
    expect(button(translate('plugins.uninstall'), versionRow('1.0.0')).disabled).toBe(false)
    fail(new Error('目录请求超时'))
    await settle()
    expect(document.querySelector('[role="dialog"] tbody')?.textContent).not.toContain('2.0.0')
    expect(api.installProviderPlugin).not.toHaveBeenCalled()
  })

  it('keeps the last installed list readable but blocks changes when the post-action reload fails', async () => {
    await mountPage()
    await openMine()
    await manageVersions()
    api.listProviderPlugins.mockRejectedValueOnce(new Error('读取已安装列表失败'))
    button(translate('plugins.activate'), versionRow('1.1.0-preview')).click()
    await settle()
    expect(document.querySelector('[role="dialog"] [role="alert"]')?.textContent).toContain('读取已安装列表失败')
    expect(button(translate('plugins.activate'), versionRow('1.1.0-preview')).disabled).toBe(true)
    expect(button(translate('plugins.uninstall'), versionRow('1.0.0')).disabled).toBe(true)
    expect(button(translate('plugins.uninstallPlugin')).disabled).toBe(true)
    await closeDetails()
    expect(button(translate('plugins.uninstallAll'), activePanel()).disabled).toBe(true)
    button(translate('plugins.refresh')).click()
    await settle()
    expect(button(translate('plugins.uninstallAll'), activePanel()).disabled).toBe(false)
  })

  it('keeps the catalog visible and disables installs when only the installed list fails', async () => {
    api.listProviderPlugins.mockRejectedValueOnce(new Error('读取已安装列表失败'))
    api.getPluginCatalog.mockResolvedValue({ plugins: [
      { id: 'codex', source: 'official', version: '1.0.0', formats: ['openai:responses'] },
    ] })
    await mountPage()
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('读取已安装列表失败')
    await pluginDialog('codex')
    expect(button(translate('plugins.add'), versionRow('1.0.0')).disabled).toBe(true)
  })
  it('opens author-written details from the name, preserves plain text, and retries a failed install', async () => {
    const introduction = '第一段介绍\n\n第二段 <b>原样显示</b>'
    api.getPluginCatalog.mockResolvedValue({ plugins: [
      { id: 'codex', source: 'registry', version: '3.0.0', name: 'Codex', author: 'Plugin Author',
        description: '短摘要', introduction, formats: ['openai:responses'] },
    ] })
    api.installProviderPlugin.mockRejectedValueOnce(new Error('下载失败'))
    await mountPage()
    await openCustom()
    expect(activePanel().textContent).not.toContain(introduction)
    const dialog = await pluginDialog('Codex')
    expect(dialog.textContent).toContain('Plugin Author')
    expect(dialog.textContent).toContain(introduction)
    expect(dialog.querySelector('b')).toBeNull()
    expect(api.installProviderPlugin).not.toHaveBeenCalled()
    button('安装插件', versionRow('3.0.0')).click()
    await settle()
    expect(dialog.querySelector('[role="alert"]')?.textContent).toContain('下载失败')
    button('安装插件', versionRow('3.0.0')).click()
    await settle()
    expect(api.installProviderPlugin).toHaveBeenCalledTimes(2)
    expect(dialog.querySelector('[role="alert"]')).toBeNull()
  })

  it('opens installed metadata and removes all versions from the details when the catalog is offline', async () => {
    api.getPluginCatalog.mockRejectedValue(new Error('目录不可用'))
    api.listProviderPlugins.mockResolvedValue([{ id: 'local', active_version: '1.0.0', versions: [
      { version: '1.0.0', formats: ['openai:chat'], name: '本地插件', description: '本地摘要', author: 'Alice', introduction: '离线介绍' },
    ] }])
    await mountPage()
    await openMine()
    const dialog = await pluginDialog('本地插件')
    expect(dialog.textContent).toContain('离线介绍')
    expect(dialog.textContent).toContain('Alice')
    expect(versionRow('1.0.0').textContent).toContain('当前版本')
    confirmDanger.mockResolvedValueOnce(true)
    api.listProviderPlugins.mockResolvedValue([])
    button(translate('plugins.uninstallPlugin'), dialog).click()
    await settle()
    expect(api.uninstallProviderPlugin).toHaveBeenCalledWith('local')
    expect(document.querySelector('[role="dialog"]')).toBeNull()
  })

  it('keeps the ownership of a legacy install ambiguous across matching source catalogs', async () => {
    api.listProviderPlugins.mockResolvedValue([{ id: 'relay', active_version: '1.0.0',
      versions: [{ name: 'Local Relay', version: '1.0.0', formats: ['openai:chat'] }] }])
    api.getPluginCatalog.mockResolvedValue({ plugins: [
      { id: 'relay', source: 'registry', name: 'Registry Relay', version: '1.0.0', formats: ['openai:chat'] },
      { id: 'relay', source: 'github', name: 'GitHub Relay', repository: 'https://github.com/example/relay',
        version: '1.0.0', formats: ['openai:chat'] },
    ] })
    await mountPage()
    await openCustom()
    for (const name of ['Registry Relay', 'GitHub Relay']) {
      const dialog = await pluginDialog(name)
      expect(dialog.textContent).toContain(translate('plugins.installedElsewhere'))
      expect(dialog.textContent).not.toContain(translate('plugins.uninstallPlugin'))
      await closeDetails()
    }
    await openMine()
    const dialog = await pluginDialog('Local Relay')
    expect(dialog.textContent).toContain(translate('plugins.uninstallPlugin'))
  })

})

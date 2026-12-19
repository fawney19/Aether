import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import ReplayDialog from '../ReplayDialog.vue'

const api = vi.hoisted(() => ({
  replay: vi.fn(),
  keys: vi.fn(),
  session: 0,
}))
vi.mock('@/api/dashboard', () => ({ dashboardApi: { replayRequest: api.replay } }))
vi.mock('@/api/client', () => ({ default: {
  captureSession: () => {
    const current = api.session
    return () => current === api.session
  },
} }))
vi.mock('@/api/endpoints/keys', () => ({ getProviderKeys: api.keys }))
vi.mock('@/api/endpoints/providers', () => ({
  getProviderOptions: async () => [{ id: 'one', name: 'One' }, { id: 'two', name: 'Two' }],
}))
vi.mock('@/i18n', async importOriginal => ({
  ...await importOriginal<typeof import('@/i18n')>(),
  useI18n: () => ({ t: (key: string) => key }),
}))

const open = ref(true)
let app: App
const plan = {
  dry_run: true, target_provider_name: 'Local', target_api_format: 'openai:chat',
  resolved_model: 'demo-model', mode: 'same_endpoint_reuse',
  method: 'POST', url: 'https://provider.example.test/chat/completions',
  request_body_available: true, request_body: { model: 'demo-model' },
}

async function settle() {
  await Promise.resolve()
  await nextTick()
}

async function replay() {
  const button = Array.from(document.querySelectorAll('button')).find(el => el.textContent?.includes('ui.replayPreview'))
  expect(button).toBeDefined()
  button!.click()
  await settle()
}

describe('ReplayDialog', () => {
  beforeEach(async () => {
    api.replay.mockReset()
    api.keys.mockReset()
    open.value = true
    app = createApp({
      setup: () => () => h(ReplayDialog, { isOpen: open.value, requestId: 'usage', detail: null }),
    })
    app.mount(document.createElement('div'))
    await settle()
  })
  afterEach(() => {
    app?.unmount()
    document.body.replaceChildren()
  })

  it('displays the actual plan without fabricating a status or elapsed time', async () => {
    expect(api.replay).not.toHaveBeenCalled()
    api.replay.mockResolvedValue(plan)
    await replay()
    const text = document.body.textContent
    expect(text).toContain('ui.replayNotSent')
    expect(text).toContain(plan.url)
    expect(text).toContain('"model": "demo-model"')
    expect(text).not.toContain('undefined')
    expect(text).not.toContain('ui.response')
  })

  it('accepts older executed responses and an empty plan on the next request', async () => {
    api.replay.mockResolvedValueOnce({
      status_code: 200, response_time_ms: 36, provider: 'Old',
      response_headers: {}, response_body: { result: 'complete' },
    })
    await replay()
    expect(document.body.textContent).toContain('36ms')
    expect(document.body.textContent).toContain('complete')
    api.replay.mockResolvedValue({ ...plan, request_body_available: false, request_body: null })
    await replay()
    expect(document.body.textContent).toContain('ui.noRequestBody')
    expect(document.body.textContent).not.toContain('36ms')
  })

  it('ignores keys from a previously selected provider', async () => {
    let finish!: (keys: unknown[]) => void
    api.keys.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
      .mockResolvedValueOnce([{ id: 'new', name: 'Latest key', health_score: 1, api_key_masked: '***' }])
    const provider = document.querySelector('select')!
    for (const id of ['one', 'two']) {
      provider.value = id
      provider.dispatchEvent(new Event('change'))
      await settle()
    }
    finish([{ id: 'old', name: 'Stale key', health_score: 1 }])
    await settle()
    expect(document.body.textContent).toContain('Latest key')
    expect(document.body.textContent).not.toContain('Stale key')
  })

  it.each(['reopen', 'session'])('ignores a late plan after %s', async action => {
    let finish!: (value: unknown) => void
    api.replay.mockImplementation(() => new Promise(resolve => { finish = resolve }))
    await replay()
    if (action === 'reopen') {
      open.value = false
      await nextTick()
      open.value = true
      await nextTick()
    } else {
      api.session++
    }
    finish(plan)
    await settle()
    expect(document.body.textContent).not.toContain(plan.url)
  })
})

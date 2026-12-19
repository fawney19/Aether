import { createApp, nextTick, reactive, type App } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { translate } from '@/i18n'
import EmailSettings from '../EmailSettings.vue'

const auth = reactive({ canOperateAdmin: true, user: { id: 'editor' } })
const { get, put, success, error } = vi.hoisted(() => ({
  get: vi.fn(), put: vi.fn(), success: vi.fn(), error: vi.fn(),
}))

vi.mock('@/stores/auth', () => ({ useAuthStore: () => auth }))
vi.mock('@/api/client', () => ({
  default: {
    get, put,
    captureSession() {
      const id = auth.user.id
      return () => id === auth.user.id
    },
  },
}))
vi.mock('@/composables/useToast', () => ({ useToast: () => ({ success, error }) }))

import { cache } from '@/utils/cache'

const fields = {
  smtp_host: 'relay.example.test', smtp_port: 587, smtp_user: 'sender',
  smtp_use_tls: true, smtp_use_ssl: false,
  smtp_from_email: 'owner@example.test', smtp_from_name: 'Local',
}
const ok = { data: { password_is_set: true, email_configured: true } }

let app: App
let root: HTMLDivElement

function input(id: string) {
  return root.querySelector<HTMLInputElement>(`#${  id}`)!
}
function fill(id: string, value: string) {
  input(id).value = value
  input(id).dispatchEvent(new Event('input'))
}
function button(label: string) {
  return Array.from(root.querySelectorAll('button')).find(item => item.textContent?.trim() === label)
}
const save = () => button(translate('ui.save'))!

async function mount() {
  app = createApp(EmailSettings)
  root = document.createElement('div')
  document.body.appendChild(root)
  app.mount(root)
  await vi.waitFor(() => expect(input('smtp-host').value).toBe(fields.smtp_host))
}

beforeEach(() => {
  cache.clear()
  vi.clearAllMocks()
  auth.user.id = 'editor'
  auth.canOperateAdmin = true
  put.mockResolvedValue(ok)
  get.mockImplementation(async path => {
    if (path === '/api/admin/system/email/templates') return { data: { templates: [] } }
    if (path === '/api/admin/system/configs') return { data: [
      ...Object.entries(fields).map(([key, value]) => ({ key, value })),
      { key: 'smtp_password', value: null, is_set: true },
      { key: 'require_email_verification', value: true },
    ] }
    throw new Error(`Unexpected request ${  path}`)
  })
})

afterEach(() => {
  app.unmount()
  root.remove()
  cache.clear()
})

describe('SMTP settings', () => {
  it('loads the saved flags and submits a single PUT, omitting an unchanged password', async () => {
    await mount()
    expect(get).toHaveBeenCalledTimes(2)
    expect(input('smtp-password').value).toBe('')
    expect(input('require-email-verification').getAttribute('aria-checked')).toBe('true')
    save().click()
    save().click()
    await vi.waitFor(() => expect(success).toHaveBeenCalledTimes(1))
    expect(put).toHaveBeenCalledTimes(1)
    expect(put).toHaveBeenCalledWith('/api/admin/system/smtp', fields)
  })

  it('preserves an unsaved password on conflicts, then clears it after the confirmed write', async () => {
    put.mockRejectedValueOnce({ response: { status: 409, data: { detail: 'Changed' } } })
    await mount()
    fill('smtp-password', 'draft')
    save().click()
    await vi.waitFor(() => expect(error).toHaveBeenCalledTimes(1))
    expect(input('smtp-password').value).toBe('draft')
    expect(put).toHaveBeenCalledWith('/api/admin/system/smtp', { ...fields, smtp_password: 'draft' })
    save().click()
    await vi.waitFor(() => expect(input('smtp-password').value).toBe(''))
    expect(success).toHaveBeenCalledTimes(1)
  })

  it('removes the login only on explicit request', async () => {
    await mount()
    put.mockResolvedValueOnce({ data: { email_configured: true, password_is_set: false } })
    root.querySelector<HTMLInputElement>('fieldset input[type=checkbox]')!.click()
    await nextTick()
    expect(input('smtp-user').disabled).toBe(true)
    save().click()
    await vi.waitFor(() => expect(input('smtp-user').value).toBe(''))
    expect(put).toHaveBeenCalledWith('/api/admin/system/smtp', {
      ...fields, smtp_user: null, clear_password: true,
    })
  })

  it('hides write actions for audit administrators', async () => {
    auth.canOperateAdmin = false
    await mount()
    expect(save()).toBeUndefined()
    expect(button(translate('ui.testConnection'))).toBeUndefined()
    expect(root.querySelector('fieldset')?.disabled).toBe(true)
    expect(put).not.toHaveBeenCalled()
  })

  it('drops a late response after a change of identity', async () => {
    await mount()
    let finish!: (result: typeof ok) => void
    put.mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
    fill('smtp-password', 'draft')
    save().click()
    auth.user.id = 'other'
    await nextTick()
    finish(ok)
    await vi.waitFor(() => expect(input('smtp-password').value).toBe(''))
    expect(success).not.toHaveBeenCalled()
    expect(save().disabled).toBe(true)
  })
})

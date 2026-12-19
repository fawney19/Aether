import { afterEach, expect, it, vi } from 'vitest'
import { handleMockRequest, setMockUserToken } from '../handler'
import { MOCK_SYSTEM_CONFIGS } from '../data'

vi.mock('@/config/demo', () => ({ isDemoMode: () => true, DEMO_ACCOUNTS: {} }))

const initial = structuredClone(MOCK_SYSTEM_CONFIGS)
afterEach(() => {
  MOCK_SYSTEM_CONFIGS.splice(0, MOCK_SYSTEM_CONFIGS.length, ...initial)
  setMockUserToken(null)
})

it('keeps only the configured flag in demo mode and rejects incomplete changes', async () => {
  setMockUserToken('demo-access-token-admin')
  const write = (body: Record<string, unknown>) => handleMockRequest({
    method: 'PUT', url: '/api/admin/system/smtp', data: JSON.stringify(body),
  })
  const fields = {
    smtp_host: 'example.test', smtp_port: 587, smtp_user: 'sender', smtp_use_tls: true,
    smtp_use_ssl: false, smtp_from_email: 'sender@example.test', smtp_from_name: 'Local',
  }
  const result = await write({ ...fields, smtp_password: 'sample-demo-input' })
  expect(result?.data).toEqual({ email_configured: true, password_is_set: true })
  expect(JSON.stringify(MOCK_SYSTEM_CONFIGS)).not.toContain('sample-demo-input')
  await expect(write({ ...fields, smtp_port: 25 })).rejects.toMatchObject({ response: { status: 400 } })
  const list = await handleMockRequest({ method: 'GET', url: '/api/admin/system/configs' })
  expect(list?.data).toContainEqual({ key: 'smtp_password', value: null, is_set: true })
  expect(list?.data).toContainEqual({ key: 'smtp_port', value: 587 })
  expect((await write({ ...fields, smtp_user: null, clear_password: true }))?.data)
    .toEqual({ email_configured: true, password_is_set: false })
})

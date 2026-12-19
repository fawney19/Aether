import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { DEMO_ACCOUNTS } from '@/config/demo'
import { handleMockRequest, setMockUserToken } from '../handler'

const roleKey = `aether.demo.role:${import.meta.env.BASE_URL}`
const request = (path: string, body = {}) => handleMockRequest({
  method: 'POST', url: `/api/auth/${path}`, data: JSON.stringify(body),
})
const signedOut = { response: { status: 401 } }

describe('static demo authentication', () => {
  beforeEach(() => {
    vi.stubEnv('VITE_DEMO_MODE', 'true')
    localStorage.removeItem(roleKey)
    setMockUserToken(null)
  })

  afterEach(() => {
    vi.unstubAllEnvs()
    localStorage.removeItem(roleKey)
    setMockUserToken(null)
  })

  it('keeps anonymous visitors signed out, including after a failed login', async () => {
    await expect(request('refresh')).rejects.toMatchObject(signedOut)
    await expect(request('login', { email: DEMO_ACCOUNTS.admin.email })).rejects.toMatchObject(signedOut)
    await expect(request('refresh')).rejects.toMatchObject(signedOut)
    localStorage.setItem(roleKey, 'unknown')
    await expect(request('refresh')).rejects.toMatchObject(signedOut)
  })

  it.each(['admin', 'user'] as const)('restores the %s role only until logout', async role => {
    const { email, password } = DEMO_ACCOUNTS[role]
    await expect(request('login', { email, password })).resolves.toMatchObject({ data: { role } })
    expect(localStorage.getItem(roleKey)).toBe(role)
    setMockUserToken(null)
    await expect(request('refresh')).resolves.toMatchObject({ data: { role } })
    await request('logout')
    expect(localStorage.getItem(roleKey)).toBeNull()
    await expect(request('refresh')).rejects.toMatchObject(signedOut)
  })
})

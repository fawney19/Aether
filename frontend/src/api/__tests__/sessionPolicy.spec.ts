import { AxiosError, type AxiosAdapter, type InternalAxiosRequestConfig } from 'axios'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import apiClient from '@/api/client'
import { authApi } from '@/api/auth'

function response(config: InternalAxiosRequestConfig, status = 200, data: unknown = {}) {
  return { config, data, status, statusText: String(status), headers: {} }
}
function unauthorized(config: InternalAxiosRequestConfig) {
  return new AxiosError('unauthorized', 'ERR_BAD_REQUEST', config, null, response(config, 401))
}

describe('session policy', () => {
  const client = apiClient['client']
  const original = client.defaults.adapter
  const requests: InternalAxiosRequestConfig[] = []

  function handle(adapter: AxiosAdapter) {
    client.defaults.adapter = async config => {
      requests.push(config)
      return adapter(config)
    }
  }

  beforeEach(() => {
    requests.length = 0
    apiClient.setToken('initial')
  })
  afterEach(() => {
    client.defaults.adapter = original
    apiClient.clearAuth(false, false)
    vi.restoreAllMocks()
  })

  it('requests the scoped user summary in a single call', async () => {
    handle(async config => response(config))
    await authApi.getCurrentUser()
    expect(requests).toHaveLength(1)
    expect(requests[0]).toMatchObject({ url: '/api/users/me', params: { include_modules: true } })
  })

  it('keeps credentials on their intended endpoints and never refreshes a public request', async () => {
    handle(async config => { throw unauthorized(config) })
    for (const path of ['/api/public/health', '/api/modules/user-status', '/api/auth/settings',
      '/api/auth/login', '/api/auth/refresh', '/api/auth/logout', '/v1/health', 'https://example.org/api/info']) {
      await expect(apiClient.post(path)).rejects.toMatchObject({ response: { status: 401 } })
    }
    expect(requests.map(r => !!r.headers.Authorization)).toEqual([
      false, false, false, false, false, true, false, false,
    ])
    expect(requests.map(r => !!r.headers['X-Client-Device-Id'])).toEqual([
      false, false, false, true, true, true, false, false,
    ])
    expect(apiClient.getToken()).toBe('initial')
  })

  it('respects a request-specific base and the public trailing slash convention', async () => {
    handle(async config => response(config))
    await apiClient.get('/api/users/me', { baseURL: 'https://example.org' })
    await apiClient.get('/api/auth/settings/?locale=en')
    for (const request of requests) {
      expect(request.headers.Authorization).toBeUndefined()
      expect(request.headers['X-Client-Device-Id']).toBeUndefined()
    }
    expect(requests[0].withCredentials).toBe(false)
  })

  it('refreshes once across simultaneous and late 401 responses', async () => {
    let release!: () => void
    const pending = new Promise<void>(resolve => { release = resolve })
    handle(async config => {
      if (config.url === '/api/auth/refresh') return response(config, 200, { access_token: 'rotated' })
      if (config.headers.Authorization === 'Bearer initial') {
        if (config.url === '/api/slow') await pending
        throw unauthorized(config)
      }
      return response(config)
    })
    const slow = apiClient.get('/api/slow')
    await Promise.all([apiClient.get('/api/first'), apiClient.get('/api/second')])
    release()
    await slow
    expect(requests.filter(r => r.url === '/api/auth/refresh')).toHaveLength(1)
    expect(requests.filter(r => r.headers.Authorization === 'Bearer rotated')).toHaveLength(3)
  })

  it('stops after one retry and keeps the rotated session', async () => {
    handle(async config => {
      if (config.url === '/api/auth/refresh') return response(config, 200, { access_token: 'rotated' })
      throw unauthorized(config)
    })
    await expect(apiClient.get('/api/users/me')).rejects.toMatchObject({ response: { status: 401 } })
    expect(requests.map(r => r.url)).toEqual(['/api/users/me', '/api/auth/refresh', '/api/users/me'])
    expect(apiClient.getToken()).toBe('rotated')
  })

  it('does not replay a request or clear a new login after the account changed', async () => {
    handle(async config => {
      apiClient.setToken('next-account')
      throw unauthorized(config)
    })
    await expect(apiClient.get('/api/users/me')).rejects.toMatchObject({ response: { status: 401 } })
    expect(requests).toHaveLength(1)
    expect(apiClient.getToken()).toBe('next-account')
  })

  it('discards successful data from an account which has already signed out', async () => {
    handle(async config => {
      apiClient.clearAuth(false, false)
      return response(config, 200, { name: 'former user' })
    })
    await expect(apiClient.get('/api/users/me')).rejects.toMatchObject({ code: 'ERR_CANCELED' })
    expect(requests).toHaveLength(1)
  })

  it('immediately invalidates reads and cannot clear a new account on a delayed logout', async () => {
    let release!: () => void
    const pending = new Promise<void>(resolve => { release = resolve })
    handle(async config => {
      await pending
      return response(config)
    })
    const oldRead = apiClient.get('/api/users/me')
    const logout = authApi.logout()
    const duplicate = authApi.logout()
    expect(apiClient.getToken()).toBeNull()
    expect(requests.map(req => req.url)).toEqual(['/api/users/me', '/api/auth/logout'])
    expect(requests[1].headers.Authorization).toBe('Bearer initial')
    await expect(apiClient.restoreSession()).rejects.toMatchObject({ code: 'ERR_CANCELED' })
    apiClient.setToken('new-account')
    release()
    await Promise.all([logout, duplicate])
    await expect(oldRead).rejects.toMatchObject({ code: 'ERR_CANCELED' })
    expect(apiClient.getToken()).toBe('new-account')
  })

  it('orders cookie changes and publishes the new login only after logout has finished', async () => {
    let release!: () => void
    const pending = new Promise<void>(resolve => { release = resolve })
    handle(async config => {
      if (config.url === '/api/auth/logout') {
        await pending
        return response(config)
      }
      return response(config, 200, { access_token: 'next-session' })
    })
    const logout = authApi.logout()
    const login = authApi.login({ email: 'next@example.org', password: 'sample' })
    expect(requests).toHaveLength(1)
    release()
    await Promise.all([logout, login])
    expect(requests[1].url).toBe('/api/auth/login')
    expect(requests[1].headers.Authorization).toBeUndefined()
    expect(apiClient.getToken()).toBe('next-session')
  })

  it('does not apply a login started before another account became active', async () => {
    handle(async config => response(config, 200, { access_token: 'stale-user' }))
    const login = authApi.login({ email: 'first@example.org', password: 'sample' })
    apiClient.setToken('second-user')
    await expect(login).rejects.toMatchObject({ code: 'ERR_CANCELED' })
    expect(apiClient.getToken()).toBe('second-user')
  })
})

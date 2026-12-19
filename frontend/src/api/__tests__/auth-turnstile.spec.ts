import { beforeEach, describe, expect, it, vi } from 'vitest'

const { postMock, loginMock } = vi.hoisted(() => ({
  postMock: vi.fn(),
  loginMock: vi.fn(),
}))

vi.mock('@/api/client', () => ({
  default: {
    post: postMock,
    login: loginMock,
  },
}))

import { authApi } from '@/api/auth'

describe('authApi turnstile payloads', () => {
  beforeEach(() => {
    postMock.mockReset()
    loginMock.mockReset()
    postMock.mockResolvedValue({ data: {} })
  })

  it('includes turnstile token when sending email verification code', async () => {
    await authApi.sendVerificationCode('alice@example.com', 'turnstile-token')

    expect(postMock).toHaveBeenCalledWith('/api/auth/send-verification-code', {
      email: 'alice@example.com',
      turnstile_token: 'turnstile-token',
    })
  })

  it('includes turnstile token when registering', async () => {
    await authApi.register({
      email: 'alice@example.com',
      username: 'alice',
      password: 'secret123',
      turnstile_token: 'turnstile-token',
    })

    expect(postMock).toHaveBeenCalledWith('/api/auth/register', {
      email: 'alice@example.com',
      username: 'alice',
      password: 'secret123',
      turnstile_token: 'turnstile-token',
    })
  })

  it('binds verification and status requests to the verification session token', async () => {
    await authApi.verifyEmail('alice@example.com', '123456', 'verification-session-token')
    await authApi.getVerificationStatus('alice@example.com', 'verification-session-token')

    expect(postMock).toHaveBeenNthCalledWith(1, '/api/auth/verify-email', {
      email: 'alice@example.com',
      code: '123456',
      verification_token: 'verification-session-token',
    })
    expect(postMock).toHaveBeenNthCalledWith(2, '/api/auth/verification-status', {
      email: 'alice@example.com',
      verification_token: 'verification-session-token',
    })
  })

  it('delegates the login to the session client without changing the payload', async () => {
    loginMock.mockResolvedValue({ access_token: 'login-access-token' })

    const result = await authApi.login({ email: 'alice@example.com', password: 'secret123' })

    expect(loginMock).toHaveBeenCalledWith({ email: 'alice@example.com', password: 'secret123' })
    expect(result.access_token).toBe('login-access-token')
  })
})

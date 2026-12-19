import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import type { RouteLocationNormalized } from 'vue-router'
import { useModuleStore } from '@/stores/modules'
import { workspaceRedirect } from '@/router/guards/authGuard'
import { checkModuleAccess } from '@/router/guards/moduleGuard'

const { getUserStatus, getAllStatus } = vi.hoisted(() => ({ getUserStatus: vi.fn(), getAllStatus: vi.fn() }))
vi.mock('@/api/modules', () => ({ modulesApi: { getUserStatus, getAllStatus } }))

describe('user module route guard', () => {
  const route = { matched: [{ meta: { module: 'management_tokens' } }] } as unknown as RouteLocationNormalized
  beforeEach(() => {
    vi.resetAllMocks()
    setActivePinia(createPinia())
  })

  it.each([true, false])('checks user status for active=%s', async active => {
    getUserStatus.mockResolvedValue({ management_tokens: { name: 'management_tokens', available: true, enabled: active, active } })
    await expect(checkModuleAccess(route, useModuleStore())).resolves.toBe(active ? null : '/dashboard')
    expect(getUserStatus).toHaveBeenCalledTimes(1)
    expect(getAllStatus).not.toHaveBeenCalled()
  })

  it('denies access when public status cannot be read', async () => {
    getUserStatus.mockRejectedValue(new Error('unavailable'))
    await expect(checkModuleAccess(route, useModuleStore())).resolves.toBe('/dashboard')
  })

  it('checks the role before fetching privileged module metadata', async () => {
    const to = { matched: [{ meta: { requiresAdmin: true, module: 'oauth' } }] } as unknown as RouteLocationNormalized
    await expect(workspaceRedirect(to, { canAccessAdmin: false }, useModuleStore())).resolves.toBe('/dashboard')
    expect(getAllStatus).not.toHaveBeenCalled()
    expect(getUserStatus).not.toHaveBeenCalled()
  })

  it.each([true, false])('allows admin configuration by availability=%s even when disabled', async available => {
    const to = { matched: [{ meta: { requiresAdmin: true } }, { meta: { module: 'oauth' } }] } as unknown as RouteLocationNormalized
    getAllStatus.mockResolvedValue({ oauth: { name: 'oauth', available, enabled: false, active: false } })
    await expect(workspaceRedirect(to, { canAccessAdmin: true }, useModuleStore()))
      .resolves.toBe(available ? null : '/admin/dashboard')
    expect(getAllStatus).toHaveBeenCalledTimes(1)
    expect(getUserStatus).not.toHaveBeenCalled()
  })
})

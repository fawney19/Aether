import type { RouteLocationNormalized } from 'vue-router'

import type { useAuthStore } from '@/stores/auth'
import type { useModuleStore } from '@/stores/modules'
import { checkModuleAccess } from './moduleGuard'

type Page = Pick<RouteLocationNormalized, 'path' | 'matched'>

export function requiresLogin(to: Page): boolean {
  return to.matched.some(record => record.meta.requiresAuth !== false)
}

/** The home page renders a session shortcut. Other public pages skip
 * restoration and the OAuth callback manages its own exchange. */
export function needsSession(to: Page): boolean {
  return to.path === '/' || requiresLogin(to)
}

export function requiresAdmin(to: Page): boolean {
  return to.matched.some(record => record.meta.requiresAdmin)
}

export async function workspaceRedirect(
  to: RouteLocationNormalized,
  auth: Pick<ReturnType<typeof useAuthStore>, 'canAccessAdmin'>,
  modules: ReturnType<typeof useModuleStore>,
) {
  const admin = requiresAdmin(to)
  if (admin && !auth.canAccessAdmin) return '/dashboard'
  return checkModuleAccess(to, modules, admin ? 'admin' : 'user')
}

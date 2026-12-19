import type { RouteLocationNormalized } from 'vue-router'
import type { useModuleStore } from '@/stores/modules'
import { log } from '@/utils/logger'

// Administrators can configure an installed module before enabling it.
// Personal routes require the module to be active.
export async function checkModuleAccess(
  to: RouteLocationNormalized,
  moduleStore: ReturnType<typeof useModuleStore>,
  scope: 'user' | 'admin' = 'user'
): Promise<string | null> {
  const moduleName = to.matched.find(record => record.meta.module)?.meta.module
  if (typeof moduleName !== 'string' || !moduleName) return null

  try {
    await moduleStore.ensureModules(scope)
    const allowed = scope === 'admin'
      ? moduleStore.isAvailable(moduleName)
      : moduleStore.isUserActive(moduleName)
    if (allowed) return null
  } catch (error) {
    log.warn('Failed to read module status', { moduleName, scope, error })
  }
  return scope === 'admin' ? '/admin/dashboard' : '/dashboard'
}

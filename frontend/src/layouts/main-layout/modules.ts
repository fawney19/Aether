import { onMounted, watch } from 'vue'
import { useModuleStore } from '@/stores/modules'

export function isAdminWorkspace(path: string, canAccessAdmin: boolean) {
  return canAccessAdmin && !path.startsWith('/dashboard') && path !== '/lab/gateway'
}

export function useNavigationModules(adminView: () => boolean, userId?: () => string | undefined) {
  const modules = useModuleStore()
  function load() {
    if (userId && !userId()) return
    void modules.loadNavigation(adminView()).catch(() => {
      // The store clears stale entries and the guard retries on direct navigation.
    })
  }
  onMounted(load)
  watch(userId ? [adminView, userId] : [adminView], load)
}

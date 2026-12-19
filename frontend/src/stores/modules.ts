import { defineStore } from 'pinia'
import { ref, shallowRef, computed } from 'vue'
import { modulesApi, type ModuleStatus, type UserModuleStatus } from '@/api/modules'
import { log } from '@/utils/logger'
import { parseApiError } from '@/utils/errorParser'

// Reuse a recent navigation read on first render only. A manual refresh
// or post-write read must still contact the gateway.
const INITIAL_STATUS_REUSE_MS = 5000

// Each scope owns its request. A logout, account change or newer snapshot
// invalidates old promises without letting their callbacks update the next user.
function moduleStatus<T>(read: () => Promise<Record<string, T>>) {
  const items = shallowRef<Record<string, T>>({})
  const loaded = ref(false)
  const loading = ref(false)
  const error = ref<string | null>(null)
  let pending: Promise<Record<string, T>> | undefined
  let revision = 0
  let fetchedAt = 0

  function replace(snapshot?: Record<string, T>) {
    revision += 1
    pending = undefined
    fetchedAt = 0
    items.value = snapshot ?? {}
    loaded.value = !!snapshot
    loading.value = false
    error.value = null
  }

  function fetch({ reuseRecent = false } = {}) {
    if (pending) return pending
    const age = Date.now() - fetchedAt
    if (reuseRecent && loaded.value && age >= 0 && age < INITIAL_STATUS_REUSE_MS) {
      return Promise.resolve(items.value)
    }
    const current = revision
    loading.value = true
    error.value = null
    pending = read()
      .then(result => {
        if (current !== revision) return {}
        items.value = result
        fetchedAt = Date.now()
        loaded.value = true
        return result
      })
      .catch((err: unknown) => {
        if (current !== revision) return {}
        items.value = {}
        loaded.value = false
        error.value = parseApiError(err, '获取模块状态失败')
        log.error('Failed to fetch module status', err)
        throw err
      })
      .finally(() => {
        if (current === revision) {
          pending = undefined
          loading.value = false
        }
      })
    return pending
  }

  return { items, loaded, loading, error, fetch, replace }
}

export const useModuleStore = defineStore('modules', () => {
  const admin = moduleStatus<ModuleStatus>(async () => modulesApi.getAllStatus())
  const personal = moduleStatus<UserModuleStatus>(async () => modulesApi.getUserStatus())
  const { items: modules, loaded, loading, error, fetch: fetchModules } = admin
  const { items: userModules, loaded: userLoaded, loading: userLoading, fetch: fetchUserModules } = personal
  let identity = 0
  let initialUserStatus = false

  function reset() {
    identity += 1
    initialUserStatus = false
    admin.replace()
    personal.replace()
  }

  function hydrateUserModules(status: Record<string, UserModuleStatus>) {
    personal.replace(status)
    initialUserStatus = true
  }

  async function ensureModules(scope: 'admin' | 'user') {
    const status = scope === 'admin' ? admin : personal
    if (!status.loaded.value) {
      await status.fetch()
      if (scope === 'user') initialUserStatus = status.loaded.value
    }
  }

  async function loadNavigation(adminView: boolean) {
    if (adminView) return ensureModules('admin')
    // Reuse the bootstrap or the first protected navigation once. Remounting
    // later revalidates the public switches after an administrator edits them.
    const reuse = initialUserStatus && userLoaded.value
    initialUserStatus = false
    if (!reuse) await fetchUserModules()
  }

  function isUserActive(moduleName: string): boolean {
    return userModules.value[moduleName]?.active === true
  }

  /**
   * 检查模块是否部署可用
   */
  function isAvailable(moduleName: string): boolean {
    return modules.value[moduleName]?.available ?? false
  }

  /**
   * 检查模块是否运行启用
   */
  function isEnabled(moduleName: string): boolean {
    return modules.value[moduleName]?.enabled ?? false
  }

  /**
   * 检查模块是否最终激活
   */
  function isActive(moduleName: string): boolean {
    return modules.value[moduleName]?.active ?? false
  }

  function refreshAfterChange() {
    // A request issued before the change cannot confirm the new setting.
    admin.replace()
    personal.replace()
    initialUserStatus = false
    return fetchModules()
  }

  /**
   * 设置模块启用状态
   * @throws 如果设置失败会抛出错误
   */
  async function setEnabled(moduleName: string, enabled: boolean) {
    const current = identity
    try {
      await modulesApi.setEnabled(moduleName, enabled)
      if (identity !== current) return false
      await refreshAfterChange()
      return identity === current
    } catch (err: unknown) {
      if (identity !== current) return false
      log.error(`Failed to set module ${moduleName} enabled=${enabled}`, err)
      error.value = parseApiError(err, '设置模块状态失败')
      // 重新抛出错误，让调用方可以获取详细错误信息
      throw err
    }
  }

  /**
   * 获取可用的管理菜单项（available 即显示）
   */
  const availableAdminMenuItems = computed(() => {
    return Object.values(modules.value)
      .filter((m) => m.available && m.admin_route)
      .sort((a, b) => a.admin_menu_order - b.admin_menu_order)
  })

  /**
   * 按分组获取可用的管理菜单项
   */
  const availableAdminMenuItemsByGroup = computed(() => {
    const items = availableAdminMenuItems.value
    const groups: Record<string, ModuleStatus[]> = {}

    for (const item of items) {
      const group = item.admin_menu_group || 'other'
      if (!groups[group]) {
        groups[group] = []
      }
      groups[group].push(item)
    }

    return groups
  })

  return {
    reset,
    hydrateUserModules,
    ensureModules,
    loadNavigation,
    userModules,
    userLoaded,
    userLoading,
    fetchUserModules,
    isUserActive,
    modules,
    loaded,
    loading,
    error,
    fetchModules,
    refreshAfterChange,
    isAvailable,
    isEnabled,
    isActive,
    setEnabled,
    availableAdminMenuItems,
    availableAdminMenuItemsByGroup,
  }
})

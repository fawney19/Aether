import { createRouter, createWebHistory } from 'vue-router'
import { useAuthStore } from '@/stores/auth'
import { useModuleStore } from '@/stores/modules'
import { log } from '@/utils/logger'
import {
  needsSession,
  resolveHomeRedirect,
  requiresLogin,
  workspaceRedirect
} from './guards'
import { routes } from './routes'

const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes
})

router.beforeEach(async (to, from, next) => {
  const requiresAuth = requiresLogin(to)

  if (!needsSession(to)) return next()

  try {
    const authStore = useAuthStore()
    const moduleStore = useModuleStore()
    const isAuthenticated = await authStore.checkAuth()

    // 首页重定向
    const homeRedirect = resolveHomeRedirect(to, from, authStore)
    if (homeRedirect !== null) return homeRedirect === '' ? next() : next(homeRedirect)

    // 需要认证但未认证
    if (requiresAuth && !isAuthenticated) {
      sessionStorage.setItem('redirectPath', to.fullPath)
      log.debug('No valid token found, redirecting to home')
      return next('/')
    }

    const redirect = await workspaceRedirect(to, authStore, moduleStore)
    if (redirect) return next(redirect)
    next()
  } catch (error) {
    log.error('Router guard error', error)
    if (requiresAuth) {
      sessionStorage.setItem('redirectPath', to.fullPath)
      return next('/')
    }
    next()
  }
})

export default router

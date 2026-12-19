<template>
  <RouterView
    v-if="showPage"
    :key="protectedPage ? authStore.user?.id : undefined"
  />
  <ToastContainer />
  <ConfirmContainer />
</template>

<script setup lang="ts">
import { computed, onMounted, onErrorCaptured, onUnmounted } from 'vue'
import { useAuthStore } from '@/stores/auth'
import ToastContainer from '@/components/common/ToastContainer.vue'
import ConfirmContainer from '@/components/common/ConfirmContainer.vue'
import {
  AUTH_SESSION_SIGNAL_KEY,
  AUTH_STATE_CHANGE_EVENT,
  parseAuthSessionSignal,
  type AuthStateChangeDetail,
} from '@/api/client'
import { NETWORK_CONFIG } from '@/config/constants'
import router from '@/router'
import { requiresAdmin, requiresLogin, workspaceRedirect } from '@/router/guards'
import { useModuleStore } from '@/stores/modules'
import { log } from '@/utils/logger'

const authStore = useAuthStore()
const protectedPage = computed(() => requiresLogin(router.currentRoute.value))
const showPage = computed(() => !protectedPage.value || (
  authStore.isAuthenticated && (!requiresAdmin(router.currentRoute.value) || authStore.canAccessAdmin)
))

// 全局错误处理器 - 只处理特定错误,避免完全吞掉所有错误
onErrorCaptured((error: Error) => {
  log.error('Error captured in component', error)
  // 对于非关键错误,不阻止传播
  return true
})

// 统一的模块加载错误处理
let moduleLoadFailureCount = 0

if (typeof window !== 'undefined') {
  // 处理未捕获的 Promise 拒绝
  window.addEventListener('unhandledrejection', (event) => {
    const error = event.reason

    // 只处理模块加载失败的情况
    if (error?.message?.includes('Failed to fetch dynamically imported module')) {
      event.preventDefault() // 阻止控制台显示这个特定错误

      if (moduleLoadFailureCount < NETWORK_CONFIG.MODULE_LOAD_RETRY_LIMIT) {
        moduleLoadFailureCount++
        log.info(`模块加载失败,尝试刷新页面 (${moduleLoadFailureCount}/${NETWORK_CONFIG.MODULE_LOAD_RETRY_LIMIT})`)
        window.location.reload()
      } else {
        // 超过最大重试次数,显示友好提示
        alert('页面加载失败,请手动刷新浏览器。如问题持续,请清除浏览器缓存后重试。')
      }
      return
    }

    // 其他 Promise 错误记录日志
    log.error('Unhandled promise rejection', event.reason)
  })

  // 处理全局错误
  window.addEventListener('error', (event) => {
    // 过滤掉常见的无害警告
    const harmlessWarnings = [
      'ResizeObserver loop completed with undelivered notifications',
      'ResizeObserver loop limit exceeded'
    ]

    const isHarmless = harmlessWarnings.some(warning =>
      event.message?.includes(warning)
    )

    if (isHarmless) {
      event.preventDefault()
      return
    }

    // 记录其他错误
    if (event.error) {
      log.error('Global error', event.error)
    } else {
      log.warn('Global error event', {
        message: event.message,
        filename: event.filename,
        lineno: event.lineno,
        colno: event.colno
      })
    }
  })
}

async function syncExternalAuthState(authenticated: boolean): Promise<void> {
  if (!authenticated) {
    if (authStore.token || authStore.user) {
      authStore.applyExternalLogout()
      await router.replace('/')
    }
    return
  }

  if (!await authStore.applyExternalLogin()) {
    if (protectedPage.value && !authStore.isAuthenticated) await router.replace('/')
    return
  }

  if (protectedPage.value) {
    const current = router.currentRoute.value
    const redirect = await workspaceRedirect(current, authStore, useModuleStore())
    if (redirect && router.currentRoute.value === current) await router.replace(redirect)
  }
}

function handleAuthStorageChange(event: StorageEvent): void {
  if (event.key !== AUTH_SESSION_SIGNAL_KEY) {
    return
  }

  const signal = parseAuthSessionSignal(event.newValue)
  if (!signal) {
    return
  }
  syncExternalAuthState(signal.authenticated).catch((err) => log.error('syncExternalAuthState failed', err))
}

function handleLocalAuthStateChange(event: Event): void {
  const authEvent = event as CustomEvent<AuthStateChangeDetail>
  if (!authEvent.detail) {
    return
  }
  if (!authEvent.detail.authenticated) {
    syncExternalAuthState(false).catch((err) => log.error('syncExternalAuthState failed', err))
  } else {
    authStore.syncToken()
  }
}

onMounted(() => {
  if (typeof window !== 'undefined') {
    window.addEventListener('storage', handleAuthStorageChange)
    window.addEventListener(AUTH_STATE_CHANGE_EVENT, handleLocalAuthStateChange as (event: Event) => void)
  }

})

onUnmounted(() => {
  if (typeof window !== 'undefined') {
    window.removeEventListener('storage', handleAuthStorageChange)
    window.removeEventListener(
      AUTH_STATE_CHANGE_EVENT,
      handleLocalAuthStateChange as (event: Event) => void,
    )
  }
})
</script>

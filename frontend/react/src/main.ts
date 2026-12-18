import './bridge/history'
import { createApp, markRaw, defineAsyncComponent, defineComponent } from 'vue'
import { createPinia } from 'pinia'
import { createI18n } from '@/i18n'
import App from '@/App.vue'
import { view } from '@/router/routes/helpers'
import { labPages } from './console/lab'
import router from '@/router'
import { useDarkMode } from '@/composables/useDarkMode'
import { preferenceKey, restoreSettings } from './domain/workspace'
import { formerLocation } from './bridge/links'
import '@/style.css'

try {
  if (!localStorage.getItem('theme') && localStorage.getItem(preferenceKey)) {
    useDarkMode().setThemeMode(restoreSettings().mode)
  }
} catch {
  /* Same behavior as the public site when local storage is disabled. */
}
const app = createApp(App)
app.use(createPinia())
app.use(createI18n())
app.provide('aether:console-frame', markRaw(defineAsyncComponent(() => import('./bridge/ConsoleFrame.vue'))))
router.beforeEach(to => {
  if (to.path === '/admin' || to.path === '/admin/') return { path: '/admin/dashboard', replace: true }
  // Personal accounts have access to their usage records. Jobs are an admin API.
  if (to.name === 'UserAsyncTasks') return { path: '/dashboard/usage', replace: true }
  return true
})
router.addRoute({ path: '/home', redirect: '/' })
// These screens are rendered directly inside the React shell.
const ReactScreen = defineComponent({ render: () => null })
router.addRoute({
  path: '/lab',
  component: view(() => import('@/layouts/MainLayout.vue')),
  meta: { requiresAuth: true },
  children: [
    { path: '', redirect: '/lab/skins' },
    ...labPages.map(tab => ({ path: tab.id, name: 'lab-' + tab.id, component: ReactScreen })),
  ],
})
window.addEventListener('hashchange', () => {
  const target = formerLocation(location.pathname, location.hash)
  if (target) void router.replace(target)
})
app.use(router)
app.mount('#app')

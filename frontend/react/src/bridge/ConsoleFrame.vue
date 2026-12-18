<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch, provide } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useReportScroll } from './reportScroll'
import { useDarkMode } from '@/composables/useDarkMode'
import { useSiteInfo } from '@/composables/useSiteInfo'
import { useI18n } from '@/i18n'
import { useAuthStore } from '@/stores/auth'
import { useModuleStore } from '@/stores/modules'
import { prefetchNavigationTarget } from '@/utils/adminNavigationPrefetch'
import { buildNavigation, buildBreadcrumbs } from '@/layouts/main-layout/navigation'
import { Overview } from '../features/Overview'
import { PersonalPeriod } from '../features/dashboard/PersonalPeriod'
import { CostBreakdown } from '../features/dashboard/CostBreakdown'
import type { Skin } from '../skins/types'
import { PeriodAnalysis } from '../features/dashboard/PeriodAnalysis'
import { SetupPrompt } from '../shared/SetupPrompt'
import type { ConsolePage } from '@/composables/useConsolePage'
import { Providers } from '../features/providers/Directory'
import { Tasks } from '../features/Tasks'
import { PersonalKeys } from '../features/PersonalKeys'
import { KeyRound, Megaphone } from 'lucide-vue-next'
import { labPages } from '../console/lab'
import { createWidgets } from './widgets'
import { mountConsole } from './mount'
import { workspaceNavigation } from '../console/navigation'
import { safeInternalNavigationPath } from '@/utils/navigationSecurity'

defineOptions({ inheritAttrs: false })
const widgets = createWidgets()
provide('aether:overview-stats', widgets.view(Overview))
provide('aether:period-analysis', widgets.view(PeriodAnalysis))
const landscapeCosts = widgets.view(CostBreakdown)
const costs = shallowRef<typeof landscapeCosts | null>(null)
provide('aether:cost-breakdown', costs)
function setDashboardLayout(layout: Skin['dashboard']) {
  costs.value = layout === 'landscape' ? landscapeCosts : null
}
provide('aether:personal-period', widgets.view(PersonalPeriod))
provide('aether:providers', widgets.view(Providers))
provide('aether:tasks', widgets.view(Tasks))
provide('aether:personal-keys', widgets.view(PersonalKeys))
const props = defineProps<{ showNotice?: boolean }>()
const root = ref<HTMLDivElement>()
const outlets = shallowRef<{ page: HTMLElement; tools: HTMLElement; notice: HTMLElement }>()
const auth = useAuthStore()
provide<ConsolePage>('aether:console-page', {
  SetupPrompt: widgets.view(SetupPrompt),
  canManage: computed(() => auth.canOperateAdmin),
})
const modules = useModuleStore()
const { siteName, siteSubtitle } = useSiteInfo()
const route = useRoute()
const router = useRouter()
const { locale, t, setLocale } = useI18n()
const { themeMode, setThemeMode } = useDarkMode()
const personal = computed(() => route.path.startsWith('/dashboard') || route.path === '/lab/gateway')
const admin = computed(() => auth.canAccessAdmin && !personal.value)
const bilingual = (zh: string, en: string) => (locale.value === 'zh-CN' ? zh : en)
watch(
  personal,
  userView => {
    if (userView && auth.canAccessAdmin && !modules.userLoaded) {
      void modules.fetchUserModules().catch(() => {
        /* fail closed as in the module guard */
      })
    }
  },
  { immediate: true },
)
const groups = computed(() => {
  const items = buildNavigation({
    canAccessAdmin: admin.value,
    modules: modules.modules,
    isModuleActive: admin.value ? modules.isActive : modules.isUserActive,
    t,
  })
  if (!admin.value) {
    items[0].items.push({
      href: '/dashboard/announcements',
      name: bilingual('系统公告', 'Announcements'),
      icon: Megaphone,
    })
    if (modules.isUserActive('management_tokens'))
      items[1].items.push({
        href: '/dashboard/management-tokens',
        name: t('guide.nav.modules.managementTokens'),
        icon: KeyRound,
      })
  }
  return items
})
const paths = computed(() =>
  workspaceNavigation(groups.value, admin.value, locale.value === 'zh-CN' ? 'zh' : 'en'),
)
const crumbs = computed(() => {
  const lab = labPages.find(tab => route.name === 'lab-' + tab.id)
  if (lab?.id === 'gateway') return [{ label: bilingual(lab.zh, lab.en) }]
  if (lab)
    return [{ label: bilingual('外观与工具', 'Appearance and tools') }, { label: bilingual(lab.zh, lab.en) }]
  if (route.name === 'ManagementTokens')
    return [{ label: t('nav.group.resources') }, { label: t('guide.nav.modules.managementTokens') }]
  if (route.name === 'UserAnalysisDetail')
    return [
      { label: t('nav.userStats'), href: '/admin/user-stats' },
      { label: bilingual('用户详情', 'User details') },
    ]
  const current = paths.value.find(group => group.items.some(item => item.path === route.path))
  const active = current?.items.find(item => item.path === route.path)
  if (current && active) return [{ label: current.title }, { label: active.label }]
  return buildBreadcrumbs({
    route,
    navigation: groups.value,
    modules: modules.modules,
    isNavActive: p => route.path === p || (p !== '/dashboard' && route.path.startsWith(p + '/')),
    t,
  })
})
const navigate = (path: string) => {
  const target = safeInternalNavigationPath(path)
  if (target) void router.push(target)
}
async function signOut() {
  await auth.logout()
  await router.replace('/')
}
const state = computed(() => ({
  site: siteName.value || 'Aether',
  subtitle: siteSubtitle.value,
  username: auth.user?.username || auth.user?.email || '—',
  caption: auth.isAdmin
    ? t('auth.role.admin')
    : auth.isAuditAdmin
      ? t('auth.role.auditAdmin')
      : t('auth.role.user'),
  role: admin.value ? ('admin' as const) : ('user' as const),
  canAccessAdmin: auth.canAccessAdmin,
  canOperateAdmin: auth.canOperateAdmin,
  lang: locale.value === 'zh-CN' ? ('zh' as const) : ('en' as const),
  setLang: (lang: 'zh' | 'en') => setLocale(lang === 'zh' ? 'zh-CN' : 'en-US'),
  mode: themeMode.value,
  setThemeMode,
  setDashboardLayout,
  info: {
    path: route.path,
    fullPath: route.fullPath,
    name: String(route.name ?? ''),
    title: crumbs.value.at(-1)?.label || '',
  },
  groups: paths.value,
  trail: crumbs.value,
  signOut,
  navigate,
  prefetch: (path: string) => prefetchNavigationTarget(router, path),
}))
let host: ReturnType<typeof mountConsole> | undefined
onMounted(() => {
  host = mountConsole(root.value!, state.value, widgets.Widgets)
  outlets.value = host.outlets
})
watch(state, value => host?.update(value))
useReportScroll(() => outlets.value?.page)
onBeforeUnmount(() => {
  host?.dispose()
})
</script>

<template>
  <div ref="root" class="console-root" />
  <template v-if="outlets">
    <Teleport :to="outlets.notice"><slot v-if="props.showNotice" name="notice" /></Teleport>
    <Teleport :to="outlets.tools"><slot name="header" /></Teleport>
    <Teleport :to="outlets.page"><slot /></Teleport>
  </template>
</template>

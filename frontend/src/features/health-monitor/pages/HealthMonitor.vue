<template>
  <div class="min-w-0 space-y-5">
    <nav
      class="flex gap-1 rounded-lg bg-muted p-1 text-sm sm:w-fit"
      :aria-label="t('nav.healthMonitor')"
    >
      <button
        v-for="tab in tabs"
        :key="tab.view"
        type="button"
        class="flex-1 whitespace-nowrap rounded-md px-4 py-1.5 transition-colors"
        :class="tab.view === view ? 'bg-background font-medium text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
        :aria-pressed="tab.view === view"
        @click="changeView(tab.view)"
      >
        {{ tab.label }}
      </button>
    </nav>
    <HealthMonitorView
      v-if="view === 'status'"
      :is-admin="admin"
      :can-publish="admin && auth.canOperateAdmin"
    />
    <HealthOverview v-else />
  </div>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useI18n } from '@/i18n'
import { useAuthStore } from '@/stores/auth'

const HealthOverview = defineAsyncComponent(() => import('../components/HealthOverview.vue'))
const HealthMonitorView = defineAsyncComponent(() => import('../components/HealthMonitorView.vue'))

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const auth = useAuthStore()
const admin = computed(() => Boolean(route.meta.requiresAdmin && auth.canAccessAdmin))
const tabs = computed(() => [
  { view: 'overview', label: t('ui.overview') },
  { view: 'status', label: t('ui.serviceStatus') },
] as const)
const view = computed(() => route.query.view === 'status' ? 'status' : 'overview')

function changeView(next: 'overview' | 'status') {
  if (next === view.value) return
  const query = { ...route.query }
  if (next === 'status') {
    query.view = 'status'
  } else {
    for (const key of ['view', 'kind', 'window', 'offset', 'object']) delete query[key]
  }
  void router.push({ query })
}
</script>

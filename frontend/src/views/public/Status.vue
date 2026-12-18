<template>
  <main class="min-h-screen bg-background text-foreground">
    <header class="border-b border-border">
      <div class="mx-auto flex max-w-6xl items-center justify-between px-5 py-4">
        <RouterLink
          to="/"
          class="flex min-w-0 items-center text-xl font-semibold text-black dark:text-white"
        >
          <SiteBrand :name="siteName" />
        </RouterLink>
        <RouterLink
          to="/"
          class="inline-flex items-center gap-2 text-sm text-muted-foreground hover:text-foreground"
        >
          <ArrowLeft class="h-4 w-4" />{{ t('site.home.section.home') }}
        </RouterLink>
      </div>
    </header>
    <div class="mx-auto max-w-6xl px-5 py-7">
      <HealthMonitorView public-page />
    </div>
  </main>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'
const { t } = useI18n()

import { ArrowLeft } from 'lucide-vue-next'
import SiteBrand from '@/components/brand/SiteBrand.vue'
import { useSiteInfo } from '@/composables/useSiteInfo'
import HealthMonitorView from '@/features/health-monitor/components/HealthMonitorView.vue'

const { siteName } = useSiteInfo()

</script>

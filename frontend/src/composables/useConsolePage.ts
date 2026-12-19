import { computed, inject, provide, type Component, type ComputedRef } from 'vue'
import type { useAuthStore } from '@/stores/auth'

export interface ConsolePage {
  SetupPrompt: Component | null
  canManage: ComputedRef<boolean>
  pluginsConfigured: ComputedRef<boolean | undefined>
}

// Both shells provide the same identity and optional service flags. Only the
// React shell supplies setup widgets. Standalone controls can render without it.
export function provideConsolePage(
  auth: Pick<ReturnType<typeof useAuthStore>, 'canOperateAdmin' | 'user'>,
  SetupPrompt: Component | null = null,
) {
  provide<ConsolePage>('aether:console-page', {
    SetupPrompt,
    canManage: computed(() => auth.canOperateAdmin),
    pluginsConfigured: computed(() => auth.user?.provider_plugins_configured),
  })
}

export function useConsolePage() {
  const page = inject<ConsolePage | null>('aether:console-page', null)
  return {
    modern: !!page?.SetupPrompt,
    SetupPrompt: page?.SetupPrompt ?? null,
    canManage: page?.canManage ?? computed(() => true),
    pluginsConfigured: page?.pluginsConfigured ?? computed(() => undefined),
  }
}

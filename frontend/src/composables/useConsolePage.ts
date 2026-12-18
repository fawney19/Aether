import { computed, inject, type Component, type ComputedRef } from 'vue'

export interface ConsolePage {
  SetupPrompt: Component
  canManage: ComputedRef<boolean>
}

// The original Vue app uses its own page controls when no React shell is mounted.
export function useConsolePage() {
  const page = inject<ConsolePage | null>('aether:console-page', null)
  return {
    modern: !!page,
    SetupPrompt: page?.SetupPrompt ?? null,
    canManage: page?.canManage ?? computed(() => true),
  }
}

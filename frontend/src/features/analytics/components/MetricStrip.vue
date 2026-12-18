<template>
  <section
    class="grid min-w-0 grid-cols-2 gap-2 sm:gap-3 xl:grid-cols-4"
    aria-live="polite"
  >
    <Card
      v-for="item in items"
      :key="item.label"
      class="min-w-0 space-y-2 p-3 sm:p-4"
    >
      <div class="flex items-center justify-between gap-1 text-xs text-muted-foreground sm:text-sm">
        {{ item.label }}<component
          :is="item.icon"
          class="size-4 shrink-0"
          aria-hidden="true"
        />
      </div>
      <p class="break-all text-xl font-semibold tracking-tight tabular-nums sm:text-2xl">
        {{ item.value }}
      </p>
      <p
        class="break-words text-xs leading-relaxed tabular-nums"
        :class="item.alert ? 'text-amber-700 dark:text-amber-300' : 'text-muted-foreground'"
      >
        {{ item.note }}
      </p>
    </Card>
  </section>
</template>

<script setup lang="ts">
import type { LucideIcon } from 'lucide-vue-next'
import { Card } from '@/components/ui'
defineProps<{ items: { label: string; value: string; note: string; icon: LucideIcon; alert?: boolean }[] }>()
</script>

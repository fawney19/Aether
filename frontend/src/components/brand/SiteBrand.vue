<script setup lang="ts">
import HeaderLogo from './HeaderLogo.vue'

defineProps<{ name: string }>()
</script>

<template>
  <span
    v-if="name === 'Aether'"
    class="wordmark"
  >
    <span class="sr-only">{{ name }}</span>
  </span>
  <span
    v-else-if="name"
    class="flex min-w-0 items-center gap-[.4em]"
  >
    <HeaderLogo size="h-[1em] w-[1.1em] shrink-0" />
    <span class="truncate">{{ name }}</span>
  </span>
</template>

<style scoped>
.wordmark {
  display: block;
  width: calc(1em * 896 / 203);
  max-width: 100%;
  aspect-ratio: 896 / 203;
  background: currentColor;
  mask: url('./aether-nav.svg') center / contain no-repeat;
}
</style>

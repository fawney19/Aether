<template>
  <svg
    xmlns="http://www.w3.org/2000/svg"
    :viewBox="AETHER_SVG_VIEWBOX"
    :class="[size, className]"
    aria-hidden="true"
    focusable="false"
  >
    <path
      :d="AETHER_FULL_PATH"
      fill-rule="evenodd"
      fill="currentColor"
    />
  </svg>
</template>

<script setup lang="ts">
import { AETHER_FULL_PATH, AETHER_SVG_VIEWBOX } from '@/constants/logoPaths'

interface Props {
  size?: string
  className?: string
}

withDefaults(defineProps<Props>(), {
  size: 'h-8 w-8',
  className: ''
})

</script>

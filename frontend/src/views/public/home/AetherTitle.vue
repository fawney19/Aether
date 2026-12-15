<script setup lang="ts">
import { onUnmounted, ref, useTemplateRef, watch } from 'vue'
import { useEventListener, useResizeObserver } from '@vueuse/core'
import { AETHER_LINE_PATHS, AETHER_SVG_VIEWBOX } from '@/constants/logoPaths'
import { markLoopSeconds } from './geometry'

const props = defineProps<{ mode: 'still' | 'live' | 'fallback' }>()
const canvas = useTemplateRef('surface')
const rendered = ref(false)
const failed = ref(false)
const fallbackReady = ref(false)
let model: Awaited<ReturnType<typeof import('./mark3d').createMark>>
let generation = 0

function resize() {
  const el = canvas.value
  if (el?.clientWidth && el.clientHeight) model?.resize(el.clientWidth, el.clientHeight)
}

async function load() {
  const el = canvas.value
  if (props.mode !== 'live' || !el || model) return
  const request = ++generation
  try {
    const { createMark } = await import('./mark3d')
    if (request !== generation) return
    const next = await createMark(el)
    if (request !== generation) {
      next?.dispose()
      return
    }
    fallbackReady.value = false
    failed.value = !next
    model = next
    resize()
  } catch {
    if (request === generation) failed.value = true
  }
}

function release() {
  ++generation
  rendered.value = false
  model?.dispose()
  model = undefined
}

// Share the panorama's frame scheduler, with an independent logo cycle.
function draw(time: number, x: number, y: number) {
  if (!model) return
  model.draw(time / markLoopSeconds, x, y)
  rendered.value = true
}

watch([canvas, () => props.mode], () => {
  fallbackReady.value = false
  if (props.mode === 'live') void load()
  else release()
}, { flush: 'post' })
useResizeObserver(canvas, resize)
useEventListener(canvas, 'webglcontextlost', event => {
  event.preventDefault()
  failed.value = true
  release()
})
useEventListener(canvas, 'webglcontextrestored', load)
onUnmounted(release)
defineExpose({ draw })
</script>

<template>
  <span
    class="aether-title"
    :class="{ rendered, fallback: fallbackReady && mode !== 'still' }"
    aria-hidden="true"
  >
    <svg
      :viewBox="AETHER_SVG_VIEWBOX"
      fill="white"
      focusable="false"
    >
      <path
        v-for="part in AETHER_LINE_PATHS"
        :key="part"
        :d="part"
      />
    </svg>
    <canvas ref="surface" />
    <!-- The same 36 s loop, pre-rendered in white for devices without WebGL. -->
    <img
      v-if="mode === 'fallback' || (mode === 'live' && failed)"
      src="./mark-loop.webp"
      alt=""
      @load="fallbackReady = true"
    >
  </span>
</template>

<style scoped>
.aether-title {
  position: relative;
  display: block;
  height: min(11.6vh, 24vw, 166px);
  aspect-ratio: 220 / 200;
  margin-inline: auto;
}
svg { display: block; width: 100%; height: 100%; }
canvas, img {
  position: absolute;
  max-width: none;
  width: 154.5455%;
  height: 140%;
  top: -20%;
  left: -27.2727%;
  visibility: hidden;
}
.rendered canvas, .fallback img { visibility: visible; }
.rendered svg, .fallback svg { visibility: hidden; }
@media (max-width: 910px) {
  .aether-title { height: min(10.4vh, 21vw, 118px); }
}
@media (max-height: 550px) {
  .aether-title { height: 9.8vh; }
}
</style>

<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, ref, useTemplateRef, watch } from 'vue'
import { useEventListener } from '@vueuse/core'
import { ArrowLeft, ArrowRight, ChevronDown } from 'lucide-vue-next'
import LoginDialog from '@/features/auth/components/LoginDialog.vue'
import { useSiteInfo } from '@/composables/useSiteInfo'
import { useI18n } from '@/i18n'
import HomeHeader from './home/HomeHeader.vue'
import AetherTitle from './home/AetherTitle.vue'
import ProjectStory from './home/ProjectStory.vue'
import { agentPaths } from './home/agentPaths'
import { usePanorama, type Chapter } from './home/usePanorama'
import { agents, skies, type Agent } from './home/gateway'

const PanoramaSetup = defineAsyncComponent(() => import('./home/PanoramaSetup.vue'))
const { t } = useI18n()
const { siteName, siteSubtitle } = useSiteInfo()
const base = import.meta.env.BASE_URL
const viewport = useTemplateRef('viewport')
const stage = useTemplateRef('stage')
const canvas = useTemplateRef('canvas')
const title = useTemplateRef('title')
const showLogin = ref(false)
const family = ref(1)
const featuredAgent = ref<Agent | null>(null)
const sky = computed(() => skies[family.value] ?? skies[1])
const { ready, markMode, expanded, showGuide, hovered, chapter, go, canPreview } = usePanorama(viewport, stage, canvas, family, title)
const panorama = computed(() => chapter.value === 0 && expanded.value)

watch(chapter, value => {
  if (value === 0) featuredAgent.value = null
})

function select(index: number) {
  if (skies[index]) family.value = index
}

function previewAgent(item: Agent) {
  hovered.value = skies.findIndex(entry => entry.id === item.family)
}

function openAgent(item: Agent) {
  featuredAgent.value = item
  select(skies.findIndex(entry => entry.id === item.family))
  go(1)
}

function focusSky(event: FocusEvent, index: number) {
  if (event.target instanceof HTMLElement && event.target.matches(':focus-visible')) hovered.value = index
}

function toggleSky(index: number) {
  expanded.value = !(expanded.value && family.value === index)
  select(index)
  go(0)
}

function collapseSky() {
  expanded.value = false
  nextTick(() => {
    stage.value?.querySelector<HTMLButtonElement>('.sky.selected')?.focus({ preventScroll: true })
  })
}

function adjacent(direction: number) {
  return (family.value + direction + skies.length) % skies.length
}

function navigate(to: Chapter) {
  if (to === 0) expanded.value = false
  if (to === 1) featuredAgent.value = null
  go(to)
}

function handleKey(event: KeyboardEvent) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || showLogin.value) return
  if (document.querySelector('[role="dialog"], [role="menu"], #home-menu.opened')) return
  if (event.key === 'Escape') {
    if (chapter.value) navigate(0)
    else if (expanded.value) collapseSky()
    return
  }
  if (event.target instanceof HTMLSelectElement) return
  if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
    const direction = event.key === 'ArrowLeft' ? -1 : 1
    const buttons = stage.value?.querySelectorAll<HTMLButtonElement>('.sky')
    const agentButtons = stage.value?.querySelectorAll<HTMLButtonElement>('.agent')
    if (!buttons || !agentButtons) return
    if (event.target instanceof HTMLButtonElement && event.target.matches('.agent')) {
      const current = Array.from(agentButtons).indexOf(event.target)
      const index = (current + direction + agents.length) % agents.length
      agentButtons[index]?.focus({ preventScroll: true })
    } else if (panorama.value) {
      const index = adjacent(direction)
      select(index)
      nextTick(() => {
        const target = stage.value?.querySelector<HTMLButtonElement>('.setup-scene .return') ?? buttons[index]
        target?.focus({ preventScroll: true })
      })
    } else {
      const current = Array.from(buttons).findIndex(button => button === event.target)
      if (current < 0) return
      buttons[(current + direction + skies.length) % skies.length]?.focus({ preventScroll: true })
    }
    event.preventDefault()
    return
  }
  if (event.target instanceof Element && event.target.closest('.setup-scene')) return
  const shortcuts: Record<string, Chapter> = {
    Home: 0, End: 2, PageUp: chapter.value === 2 ? 1 : 0, PageDown: chapter.value === 0 ? 1 : 2,
  }
  const to = shortcuts[event.key]
  if (to === undefined) return
  event.preventDefault()
  if (!event.repeat) navigate(to)
}
useEventListener(window, 'keydown', handleKey)
</script>

<template>
  <main
    ref="viewport"
    class="landing"
    :class="{ 'has-scene': ready, 'at-start': chapter === 0, 'is-expanded': panorama }"
    :style="{ '--tint': sky.color }"
  >
    <div class="scroll-track">
      <div
        ref="stage"
        class="stage"
      >
        <HomeHeader
          :name="siteName"
          :subtitle="siteSubtitle"
          :chapter="chapter"
          @navigate="navigate"
          @login="showLogin = true"
        />
        <div
          class="landscape"
          aria-hidden="true"
        >
          <div class="posters">
            <div
              v-for="item in skies"
              :key="item.id"
              class="poster"
            />
          </div>
          <canvas
            ref="canvas"
            class="mountains"
          />
          <div class="exposure" />
        </div>
        <div
          class="intro"
          :inert="chapter !== 0 || panorama"
        >
          <h1 class="intro-title">
            <template v-if="siteName === 'Aether'">
              <span class="sr-only">{{ siteName }}</span>
              <AetherTitle
                ref="title"
                :mode="markMode"
              />
            </template>
            <span
              v-else
              class="custom-title"
            >{{ siteName }}</span>
          </h1>
        </div>
        <div
          class="skies"
          role="group"
          :inert="chapter !== 0"
          :aria-label="t('site.home.panorama')"
        >
          <button
            v-for="(item, index) in skies"
            :key="item.id"
            type="button"
            class="sky"
            :class="{ lit: chapter === 0 && !panorama && hovered === index, selected: family === index }"
            :style="{ '--highlight': item.color }"
            :inert="panorama && family !== index"
            :tabindex="panorama ? -1 : undefined"
            :aria-label="t(panorama ? 'site.home.collapse' : 'site.home.expand', { name: item.name })"
            :aria-expanded="panorama && family === index"
            @pointerenter="canPreview($event) && (hovered = index)"
            @pointerleave="hovered = -1"
            @focus="focusSky($event, index)"
            @blur="hovered === index && (hovered = -1)"
            @click="toggleSky(index)"
          >
            <span class="sky-label">
              <span class="sky-name">
                <span
                  class="sky-icon"
                  :style="{ maskImage: 'url(' + base + item.icon + ')' }"
                />
                {{ item.name }}
              </span>
            </span>
          </button>
        </div>

        <PanoramaSetup
          v-if="showGuide"
          :inert="!panorama"
          :sky="sky"
          :site="siteName"
          @close="collapseSky"
        />

        <div
          v-if="chapter === 0"
          class="opening-nav"
        >
          <button
            v-if="panorama"
            type="button"
            :aria-label="t('site.home.switch', { name: skies[adjacent(-1)]?.name })"
            @click="select(adjacent(-1))"
          >
            <ArrowLeft /> {{ skies[adjacent(-1)]?.name }}
          </button>
          <button
            type="button"
            class="descend"
            :aria-label="t('site.home.about')"
            @click="navigate(1)"
          >
            <span v-if="panorama">{{ t('site.home.about') }}</span>
            <ChevronDown />
          </button>
          <button
            v-if="panorama"
            type="button"
            :aria-label="t('site.home.switch', { name: skies[adjacent(1)]?.name })"
            @click="select(adjacent(1))"
          >
            {{ skies[adjacent(1)]?.name }} <ArrowRight />
          </button>
        </div>

        <section
          class="agents"
          :inert="chapter !== 0 || panorama"
          :aria-label="t('site.home.connection')"
          @pointerleave="hovered = -1"
          @focusout="hovered = -1"
        >
          <button
            v-for="item in agents"
            :key="item.id"
            type="button"
            class="agent"
            :aria-label="t('site.home.openAgent', { agent: item.name })"
            @pointerenter="canPreview($event) && previewAgent(item)"
            @focus="previewAgent(item)"
            @click="openAgent(item)"
          >
            <svg
              viewBox="0 0 40 40"
              aria-hidden="true"
            >
              <path
                :d="agentPaths[item.id]"
                fill="currentColor"
                fill-rule="evenodd"
              />
            </svg>
            <span>{{ item.name }}</span>
          </button>
        </section>

        <ProjectStory
          :site="siteName"
          :chapter="chapter"
          :agent="featuredAgent"
          @navigate="navigate"
        />
      </div>
    </div>
  </main>

  <LoginDialog v-model="showLogin" />
</template>

<style scoped src="./home/landing.css"></style>

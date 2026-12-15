<script setup lang="ts">
import { computed } from 'vue'
import { ChevronDown, ChevronUp } from 'lucide-vue-next'
import { useI18n } from '@/i18n'
import { skies, type Agent } from './gateway'
import type { Chapter } from './usePanorama'

const props = defineProps<{ site: string, chapter: Chapter, agent: Agent | null }>()
const emit = defineEmits<{ navigate: [chapter: Chapter] }>()
const { t, locale } = useI18n()
const overview = computed(() => {
  const { agent, site } = props
  const family = skies.find(sky => sky.id === agent?.family)
  return agent && family
    ? t('site.home.agentOverview', { site, agent: agent.name, family: family.name })
    : t('site.home.overview', { site })
})
const features = [
  ['site.home.adapt', 'site.home.adaptDetail'],
  ['site.home.routeTitle', 'site.home.routeDetail'],
  ['site.home.usage', 'site.home.usageDetail'],
] as const
</script>

<template>
  <div
    class="story"
    :lang="locale"
  >
    <section
      class="about"
      aria-labelledby="about-title"
      :inert="chapter !== 1"
    >
      <p class="chapter-title">
        {{ t('site.home.about') }}
      </p>
      <h2 id="about-title">
        <span>{{ t('site.home.introFirst') }}</span>
        <span>{{ t('site.home.introLast') }}</span>
      </h2>
      <p class="overview">
        {{ overview }}
      </p>
    </section>

    <section
      class="features"
      aria-labelledby="features-title"
      :inert="chapter !== 2"
    >
      <p class="chapter-title">
        {{ t('site.home.features') }}
      </p>
      <h2 id="features-title">
        {{ t('site.home.capabilities') }}
      </h2>
      <ol>
        <li
          v-for="([title, detail], index) in features"
          :key="title"
        >
          <span aria-hidden="true">0{{ index + 1 }}</span>
          <div>
            <h3>{{ t(title) }}</h3>
            <p>{{ t(detail) }}</p>
          </div>
        </li>
      </ol>
    </section>

    <button
      type="button"
      class="step"
      :inert="!chapter"
      @click="emit('navigate', chapter === 2 ? 0 : 2)"
    >
      <template v-if="chapter === 2">
        {{ t('site.home.toTop') }} <ChevronUp />
      </template>
      <template v-else>
        {{ t('site.home.features') }} <ChevronDown />
      </template>
    </button>
  </div>
</template>

<style scoped>
.story {
  --gutter: max(10vw, (100vw - 1640px) / 2);
  --copy-size: clamp(16px, min(1.26vw, 2.18dvh), 23px);
  --flow: 1;
  position: absolute;
  inset: 0;
  z-index: 3;
  pointer-events: none;
  color: #fff;
  text-shadow: 0 2px 23px #070f2266;
}
.story section {
  position: absolute;
  top: 47%;
  width: min(40vw, 660px);
  font-size: var(--copy-size);
  line-height: 1.83;
  letter-spacing: .015em;
}
.story section:not([inert]) {
  pointer-events: auto;
  user-select: text;
}
.about {
  --accent: #ffdbb3;
  left: var(--gutter);
  opacity: calc(var(--arrive) * (1 - var(--leave)));
  transform: translateY(calc(-50% + var(--flow) * (12dvh * (1 - var(--arrive)) - 18dvh * var(--leave))));
}
.features {
  --accent: #b2daff;
  right: var(--gutter);
  opacity: var(--reveal);
  transform: translateY(calc(-50% + var(--flow) * 15dvh * (1 - var(--reveal))));
}
.chapter-title {
  display: flex;
  gap: 1em;
  align-items: center;
  font-weight: 500;
  font-size: clamp(12px, .81em, 16px);
  color: var(--accent);
  letter-spacing: .19em;
  margin-bottom: clamp(14px, 2.8dvh, 34px);
  text-transform: uppercase;
}
.chapter-title::before {
  content: '';
  width: 3em;
  height: 1px;
  background: currentColor;
}
.story h2 {
  font-size: clamp(42px, min(4.65vw, 8.6dvh), 87px);
  line-height: 1.24;
  font-weight: 500;
  letter-spacing: -.037em;
  margin: 0 0 clamp(20px, 3dvh, 35px) -.035em;
}
.story h2 span { display: block; }
.story h2 span + span { color: #ffe9d4; }
.overview { max-width: 28em; text-wrap: balance; }
.story:lang(en) h2 { font-family: 'TiemposText', Georgia, serif; font-weight: 400; letter-spacing: -.046em; line-height: 1.11; }
.story:lang(en) section { letter-spacing: .005em; line-height: 1.62; }
.features h2 { font-size: clamp(31px, min(3.13vw, 6.22dvh), 62px); }
.features ol { list-style: none; padding: 0; margin: 0; }
.features li {
  display: flex;
  gap: 1.4em;
  border-top: 1px solid #dbe9ff45;
  transform: translateY(calc(var(--flow) * var(--offset) * (1 - var(--reveal))));
  opacity: clamp(0, calc(1.7 * var(--reveal) - var(--lag)), 1);
  padding: clamp(12px, 2.12dvh, 28px) 0;
  font-size: .93em;
  line-height: 1.66;
}
.features li:last-child { padding-bottom: 0; }
.features li:nth-child(1) { --offset: 1.2em; --lag: 0; }
.features li:nth-child(2) { --offset: 2.4em; --lag: .25; }
.features li:nth-child(3) { --offset: 3.6em; --lag: .5; }
.features li span {
  font: 400 .82em/2.1 var(--mono);
  color: var(--accent);
  letter-spacing: .04em;
}
.features h3 { font-size: 1.24em; font-weight: 500; line-height: 1.4; margin: 0 0 .26em; }
.features li p { color: #dee9fa; text-wrap: pretty; }
.story .step {
  display: inline-flex;
  align-items: center;
  gap: .82em;
  min-height: 44px;
  font-weight: 500;
  color: inherit;
  font-family: inherit;
  user-select: none;
  position: absolute;
  bottom: max(env(safe-area-inset-bottom), 3.1%);
  left: 50%;
  transform: translateX(-50%);
  opacity: calc(var(--arrive) * .82);
  pointer-events: auto;
  font-size: clamp(13px, 1.04vw, 17px);
  letter-spacing: .065em;
}
.story svg { width: 1.16em; height: 1.16em; transition: transform .3s ease; }
.story [inert] { pointer-events: none; }
.step:hover svg { transform: translateY(.24em); }
@media (max-aspect-ratio: 6/5) {
  .story { --gutter: 8vw; }
  .story section { width: min(48vw, 580px); }
}
@media (max-width: 760px), (max-aspect-ratio: 4/5) {
  .story { --gutter: 8vw; --copy-size: clamp(15px, 3.85vw, 19px); }
  .story section { width: calc(100% - 2 * var(--gutter)); max-width: 530px; }
  .story .about { top: 38%; }
  .story h2 { font-size: clamp(35px, min(9.5vw, 7dvh), 62px); }
  .features h2 { font-size: clamp(26px, 6.7vw, 42px); }
  .features li { gap: 1em; font-size: .96em; }
  .story .step { bottom: max(1.8%, env(safe-area-inset-bottom)); }
}
@media (max-height: 700px) {
  .story { --copy-size: 14px; }
  .story section { line-height: 1.6; }
  .story .chapter-title, .story h2 { margin-bottom: 13px; }
  .features li { padding: 10px 0; line-height: 1.48; }
  .features h3 { margin-bottom: .13em; }
  .story .step { bottom: 1%; }
}
@media (max-height: 620px) and (max-width: 400px) {
  .story .about { top: 39%; }
  .story .features h2 { font-size: clamp(22px, 6.8vw, 26px); }
  .features li { padding: 8px 0; }
  .features li span { display: none; }
}
@media (max-height: 520px) {
  .story { --gutter: 7vw; --copy-size: 13px; }
  .story section, .story .about { top: 52%; width: min(61vw, 550px); line-height: 1.5; }
  .story h2 { font-size: min(4.1vw, 8.5dvh); margin-bottom: 9px; }
  .story h2 span { display: inline-block; margin-right: .17em; }
  .chapter-title { display: none; }
  .features h2 { font-size: 6.4dvh; }
  .features li { padding: 1.35dvh 0; font-size: 12px; }
  .features li span { display: none; }
  .features h3 { font-size: 1.1em; margin: 0 .6em 0 0; }
  .features h3, .features li p { display: inline; }
  .story .step { min-height: 32px; bottom: 1%; font-size: 12px; }
}
@media (prefers-reduced-motion: reduce) {
  .story { --flow: 0; }
  .story svg { transition: none; }
}
</style>

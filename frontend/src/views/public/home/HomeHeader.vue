<script setup lang="ts">
import { computed, ref } from 'vue'
import { RouterLink } from 'vue-router'
import { ArrowUpRight, Menu, X } from 'lucide-vue-next'
import { onClickOutside } from '@vueuse/core'
import LanguageSwitcher from '@/components/common/LanguageSwitcher.vue'
import ThemeModeButton from '@/components/common/ThemeModeButton.vue'
import GithubIcon from '@/components/brand/GithubIcon.vue'
import SiteBrand from '@/components/brand/SiteBrand.vue'
import { useI18n } from '@/i18n'
import { useAuthStore } from '@/stores/auth'
import type { Chapter } from './usePanorama'

defineProps<{ name: string, subtitle: string, chapter: Chapter }>()
const emit = defineEmits<{ navigate: [chapter: Chapter], login: [] }>()
const auth = useAuthStore()
const { t } = useI18n()
const menu = ref(false)
const header = ref<HTMLElement | null>(null)
const dashboard = computed(() => auth.canAccessAdmin ? '/admin/dashboard' : '/dashboard')
onClickOutside(header, () => { menu.value = false })
</script>

<template>
  <header
    ref="header"
    class="home-header"
    @keydown.esc="menu = false"
  >
    <button
      class="home-link"
      type="button"
      :aria-label="t('site.home.backHome')"
      :title="subtitle"
      @click="menu = false; emit('navigate', 0)"
    >
      <SiteBrand :name="name" />
    </button>

    <nav
      id="home-menu"
      :aria-label="t('site.home.navigation')"
      :class="{ opened: menu }"
      @click="menu = false"
    >
      <button
        type="button"
        :aria-current="chapter === 1 ? 'location' : undefined"
        @click="emit('navigate', 1)"
      >
        {{ t('site.home.about') }}
      </button>
      <button
        type="button"
        :aria-current="chapter === 2 ? 'location' : undefined"
        @click="emit('navigate', 2)"
      >
        {{ t('site.home.features') }}
      </button>
      <RouterLink to="/guide">
        {{ t('site.home.guide') }}
      </RouterLink>
      <a
        href="https://github.com/fawney19/Aether"
        target="_blank"
        rel="noopener noreferrer"
        :title="t('common.githubRepository')"
      >
        GitHub <GithubIcon class="repo-icon" />
      </a>
    </nav>

    <div class="utilities">
      <ThemeModeButton />
      <LanguageSwitcher />
      <RouterLink
        v-if="auth.isAuthenticated"
        :to="dashboard"
        class="account"
      >
        {{ t('site.home.enterDashboard') }} <ArrowUpRight />
      </RouterLink>
      <button
        v-else
        type="button"
        class="account"
        @click="menu = false; emit('login')"
      >
        {{ t('site.home.login') }} <ArrowUpRight />
      </button>
      <button
        class="compact-menu"
        type="button"
        :aria-label="t(menu ? 'common.closeMenu' : 'common.openMenu')"
        :aria-expanded="menu"
        aria-controls="home-menu"
        @click="menu = !menu"
      >
        <X v-if="menu" />
        <Menu v-else />
      </button>
    </div>
  </header>
</template>

<style scoped>
.home-header {
  position: absolute;
  inset: 0 0 auto;
  z-index: 5;
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
  align-items: center;
  gap: 20px;
  padding: max(env(safe-area-inset-top), clamp(16px, 3.4vh, 36px)) 4.6vw 0;
  color: #fff;
  font-size: clamp(13px, .94vw, 15px);
  letter-spacing: .005em;
  text-shadow: 0 1px 14px #02091488;
}
.home-header button, nav { font-family: inherit; }
.home-link, nav, nav > *, .utilities, .account {
  display: flex;
  align-items: center;
}
.home-link {
  justify-self: start;
  min-width: 0;
  max-width: 100%;
  font-size: clamp(20px, 1.53vw, 26px);
  font-weight: 500;
  letter-spacing: -.055em;
  white-space: nowrap;
  min-height: 42px;
}
nav { gap: clamp(22px, 2.25vw, 40px); }
nav > * { height: 42px; white-space: nowrap; opacity: .84; transition: opacity .22s; }
nav > *:hover, nav [aria-current] { opacity: 1; }
nav button { position: relative; }
nav button::after {
  content: '';
  position: absolute;
  inset: auto 4% 2px;
  height: 1px;
  background: currentColor;
  transform: scaleX(0);
  transition: transform .3s;
}
nav button:hover::after, nav [aria-current]::after { transform: scaleX(1); }
.repo-icon { display: none; }
.utilities { gap: 2px; justify-self: end; }
.utilities :deep(button:not(.account)) { color: #ffffffe6; transition: background .25s; }
.utilities :deep(button:not(.account):hover) { background: #ffffff19; }
.utilities :deep(svg) { width: 18px; height: 18px; }
.utilities .account {
  justify-content: center;
  gap: .62em;
  margin-left: clamp(10px, 1.24vw, 28px);
  padding: 0 1.16em;
  min-height: 36px;
  background: #0a17232e;
  border: 1px solid #ffffff78;
  border-radius: 8px;
  transition: background .25s, border-color .25s;
  white-space: nowrap;
  font-weight: 500;
}
.utilities .account:hover { background: #ffffff1c; border-color: #ffffffcf; }
.utilities .account svg { width: 1.12em; height: 1.12em; }
.compact-menu { display: none; }
@media (min-width: 1800px) {
  .home-header {
    padding-inline: 6vw;
    padding-top: min(3.2vh, 44px);
    font-size: clamp(15px, .75vw, 17px);
  }
  .home-link { font-size: clamp(26px, 1.2vw, 28px); }
  nav { gap: min(2vw, 52px); }
  .utilities .account { min-height: 2.5em; }
}
@media (max-width: 1140px) {
  .home-header { gap: 12px; padding-inline: 3.5vw; }
  nav { gap: 2vw; }
}
@media (max-width: 900px), (max-height: 540px) {
  .home-header { display: flex; justify-content: space-between; padding-inline: 4vw; padding-top: max(9px, env(safe-area-inset-top)); }
  .compact-menu { display: inline-grid; place-items: center; width: 38px; height: 42px; }
  .compact-menu svg { width: 21px; height: 21px; }
  .utilities .account { min-height: 36px; margin: 0 3px 0 6px; padding-inline: 12px; }
  nav {
    display: none;
    position: absolute;
    inset: calc(100% + 8px) 4vw auto auto;
    max-height: 76dvh;
    overflow-y: auto;
    min-width: 188px;
    background: #0b1320fa;
    box-shadow: 0 18px 60px #01071261;
    border: 1px solid #ffffff24;
    border-radius: 14px;
    padding: 9px 16px;
  }
  nav.opened { display: grid; gap: 0; }
  nav > * { height: 44px; justify-content: space-between; }
  nav button::after { inset-inline: 0; opacity: .45; }
  .repo-icon { display: inline; width: 17px; height: 17px; }
}
@media (max-width: 500px) {
  .home-header { padding-inline: 4.4vw 2vw; gap: 3px; }
  .home-link { font-size: 20px; }
  .utilities { gap: 0; }
  .utilities :deep(button:not(.account)) { width: 35px; height: 44px; }
  .utilities .account { padding-inline: 11px; min-height: 33px; font-size: 13px; }
  .utilities .account svg { display: none; }
}
@media (max-width: 370px) {
  .home-link { font-size: 18px; }
}
</style>

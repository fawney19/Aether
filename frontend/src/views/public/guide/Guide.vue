<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink, useRoute } from 'vue-router'
import {
  ArrowLeft, ArrowRight, ArrowUpRight, Blocks, BookOpen, Check, ChevronDown, Copy,
  HelpCircle, Layers, Link2, Network, Rocket, Search, SlidersHorizontal,
} from 'lucide-vue-next'
import SiteBrand from '@/components/brand/SiteBrand.vue'
import LanguageSwitcher from '@/components/common/LanguageSwitcher.vue'
import ThemeModeButton from '@/components/common/ThemeModeButton.vue'
import { useSiteInfo } from '@/composables/useSiteInfo'
import { useClipboard } from '@/composables/useClipboard'
import { useI18n } from '@/i18n'
import { chapters, guideApiBase, guidePath } from './content'

const route = useRoute()
const { locale, t } = useI18n()
const { siteName } = useSiteInfo()
const { copyToClipboard } = useClipboard()
const lang = computed(() => locale.value === 'zh-CN' ? 0 : 1)
const tr = (zh: string, en: string) => lang.value === 0 ? zh : en
const chapterIndex = computed(() => Math.max(0, chapters.findIndex(item => item.id === route.meta.guide)))
const chapter = computed(() => chapters[chapterIndex.value])
const icons = [Rocket, Network, BookOpen, Layers, SlidersHorizontal, Blocks, HelpCircle]
const query = ref('')
const screen = ref<HTMLElement>()
const active = ref('')
const copied = ref('')
const developer = ref(false)
const gateway = ref(window.location.origin)
const base = computed(() => guideApiBase(gateway.value))
const install = computed(() => developer.value
  ? 'npm --prefix frontend ci\nnpm --prefix frontend/react ci\nmake dev-backend'
  : 'git clone https://github.com/fawney19/Aether.git\ncd Aether\ncp .env.example .env\nchmod 600 .env\n./generate_keys.sh')
const start = computed(() => developer.value
  ? 'APP_PORT=8084 npm --prefix frontend run dev:react'
  : 'docker compose pull && docker compose up -d')
const example = computed(() => `curl "${base.value}/models" \\\n  -H "Authorization: Bearer $AETHER_API_KEY"`)
const results = computed(() => {
  const search = query.value.trim().toLocaleLowerCase()
  if (!search) return []
  return chapters.flatMap(item => item.sections
    .filter(section => [...item.title, ...section.title, ...section.body]
      .some(text => text.toLocaleLowerCase().includes(search)))
    .map(section => ({
      path: `${guidePath(item)}#${section.id}`,
      title: section.title[lang.value],
      chapter: item.title[lang.value],
    })))
})
let timer: ReturnType<typeof setTimeout> | undefined
async function copy(key: string, value: string) {
  if (!await copyToClipboard(value, false)) return
  clearTimeout(timer)
  copied.value = key
  timer = setTimeout(() => { copied.value = '' }, 1800)
}

function updateActive() {
  const sections = screen.value?.querySelectorAll<HTMLElement>('article section[id]')
  if (!sections?.length) return
  let current = sections[0]
  for (const section of sections) {
    if (section.getBoundingClientRect().top > 145) break
    current = section
  }
  active.value = current.id
}

async function openChapter() {
  query.value = ''
  await nextTick()
  const target = document.getElementById(route.hash.slice(1))
  if (target && screen.value?.contains(target)) {
    const details = target.querySelector('details')
    if (details) details.open = true
    target.scrollIntoView({ block: 'start' })
  } else {
    screen.value?.scrollTo({ top: 0 })
  }
  updateActive()
}
watch(() => route.fullPath, openChapter)
onMounted(openChapter)
onBeforeUnmount(() => clearTimeout(timer))
</script>

<template>
  <div
    ref="screen"
    class="guide"
    @scroll.passive="updateActive"
    @keydown.esc="query = ''"
  >
    <header>
      <div class="bar">
        <RouterLink
          to="/"
          class="brand"
          :aria-label="t('site.home.backHome')"
        >
          <SiteBrand :name="siteName" />
        </RouterLink>
        <span>{{ t('site.home.guide') }}</span>
        <div class="tools">
          <LanguageSwitcher />
          <ThemeModeButton />
          <RouterLink to="/dashboard">
            {{ tr('控制台', 'Console') }} <ArrowUpRight />
          </RouterLink>
        </div>
      </div>
    </header>
    <div class="page">
      <nav :aria-label="t('site.home.guide')">
        <label class="search">
          <Search />
          <input
            v-model="query"
            type="search"
            :placeholder="tr('搜索指南', 'Search the guide')"
            :aria-label="tr('搜索指南', 'Search the guide')"
          >
        </label>
        <div
          v-if="query.trim()"
          class="results"
        >
          <p v-if="!results.length">
            {{ tr('没有找到相关章节', 'No matching sections') }}
          </p>
          <RouterLink
            v-for="hit in results"
            :key="hit.path"
            :to="hit.path"
            @click="query = ''"
          >
            <small>{{ hit.chapter }}</small>
            {{ hit.title }}
          </RouterLink>
        </div>
        <div class="chapters">
          <RouterLink
            v-for="(item, index) in chapters"
            :key="item.id"
            :to="guidePath(item)"
            :class="{ selected: item.id === chapter.id }"
          >
            <component :is="icons[index]" />{{ item.title[lang] }}
          </RouterLink>
        </div>
        <RouterLink
          to="/status"
          class="status"
        >
          {{ tr('服务状态', 'Service status') }} <ArrowUpRight />
        </RouterLink>
      </nav>

      <article>
        <span class="kicker">{{ t('site.home.guide') }} &nbsp; / &nbsp; 0{{ chapterIndex + 1 }}</span>
        <h1>{{ chapter.title[lang] }}</h1>
        <p class="intro">
          {{ chapter.intro[lang] }}
        </p>
        <div
          v-if="chapter.id === 'architecture'"
          class="flow"
        >
          <template
            v-for="(stage, index) in chapter.sections"
            :key="stage.id"
          >
            <ArrowRight v-if="index" />
            <RouterLink
              :to="'#' + stage.id"
              :class="{ selected: active === stage.id }"
            >
              {{ stage.title[lang] }}
            </RouterLink>
          </template>
        </div>
        <section
          v-for="(section, index) in chapter.sections"
          :id="section.id"
          :key="chapter.id + section.id"
        >
          <details
            v-if="chapter.id === 'faq'"
            :open="index === 0 || route.hash === '#' + section.id"
          >
            <summary>{{ section.title[lang] }} <ChevronDown /></summary>
            <p>{{ section.body[lang] }}</p>
          </details>
          <template v-else>
            <h2>
              <RouterLink :to="'#' + section.id">
                {{ section.title[lang] }} <Link2 />
              </RouterLink>
            </h2>
            <p>{{ section.body[lang] }}</p>
          </template>
          <template v-if="section.id === 'production'">
            <div class="switcher">
              <button
                type="button"
                :aria-pressed="!developer"
                @click="developer = false"
              >
                Docker Compose
              </button>
              <button
                type="button"
                :aria-pressed="developer"
                @click="developer = true"
              >
                {{ tr('本地开发', 'Local development') }}
              </button>
            </div>
            <p v-if="developer">
              {{ tr('在已有项目根目录安装依赖并启动网关。先准备好 Rust、Node.js、Docker 和项目的 .env 文件。', 'Prepare Rust, Node.js, Docker and the project .env file. Install dependencies and start the gateway from the repository root.') }}
            </p>
            <div class="code">
              <pre><code>{{ install }}</code></pre>
              <button
                type="button"
                :aria-label="tr('复制安装命令', 'Copy installation commands')"
                @click="copy('install', install)"
              >
                <Check v-if="copied === 'install'" /><Copy v-else />
              </button>
            </div>
            <p>{{ developer ? tr('保留网关进程，在另一个终端启动 React 控制台。', 'Keep the gateway running and start the React console in another terminal.') : tr('在 .env 中设置初始管理员密码 ADMIN_PASSWORD，再启动服务。', 'Set the initial ADMIN_PASSWORD in .env before starting the services.') }}</p>
            <div class="code">
              <pre><code>{{ start }}</code></pre>
              <button
                type="button"
                :aria-label="tr('复制启动命令', 'Copy start command')"
                @click="copy('start', start)"
              >
                <Check v-if="copied === 'start'" /><Copy v-else />
              </button>
            </div>
          </template>
          <template v-if="section.id === 'config-steps' || section.id === 'reverse-proxy'">
            <label class="gateway">
              {{ tr('网关地址', 'Base URL') }}
              <input
                v-model="gateway"
                type="url"
                autocomplete="off"
                spellcheck="false"
                :aria-invalid="!base"
                @input="copied = ''"
              >
            </label>
            <div
              v-if="base"
              class="code"
            >
              <pre><code>{{ section.id === 'config-steps' ? example : base }}</code></pre>
              <button
                type="button"
                :aria-label="tr('复制示例', 'Copy example')"
                @click="copy(section.id, section.id === 'config-steps' ? example : base)"
              >
                <Check v-if="copied === section.id" /><Copy v-else />
              </button>
            </div>
            <p
              v-else
              role="alert"
            >
              {{ tr('请输入 HTTP 或 HTTPS 网关地址，不含账号或查询参数。', 'Use an HTTP or HTTPS gateway URL without credentials or query parameters.') }}
            </p>
          </template>
          <RouterLink
            v-if="section.link"
            :to="section.link"
            class="action"
          >
            {{ section.link === '/status' ? tr('查看服务状态', 'Check service status') : section.link.startsWith('/admin') ? tr('在管理控制台打开', 'Open in admin console') : tr('在个人控制台打开', 'Open in personal console') }}
            <ArrowUpRight />
          </RouterLink>
        </section>
        <footer>
          <RouterLink
            v-if="chapterIndex > 0"
            :to="guidePath(chapters[chapterIndex - 1])"
          >
            <ArrowLeft /> {{ chapters[chapterIndex - 1].title[lang] }}
          </RouterLink>
          <RouterLink
            v-if="chapterIndex < chapters.length - 1"
            class="next"
            :to="guidePath(chapters[chapterIndex + 1])"
          >
            {{ chapters[chapterIndex + 1].title[lang] }} <ArrowRight />
          </RouterLink>
        </footer>
      </article>
      <aside>
        <strong>{{ tr('本页目录', 'On this page') }}</strong>
        <RouterLink
          v-for="section in chapter.sections"
          :key="section.id"
          :to="'#' + section.id"
          :class="{ current: active === section.id }"
        >
          {{ section.title[lang] }}
        </RouterLink>
      </aside>
    </div>
  </div>
</template>

<style scoped src="./guide.css"></style>

<script setup lang="ts">
import { computed, onMounted, ref, useTemplateRef, watch } from 'vue'
import { useTimeoutFn } from '@vueuse/core'
import { Check, ChevronDown, ChevronLeft, Copy, FolderOpen } from 'lucide-vue-next'
import CodeHighlight from '@/components/common/CodeHighlight.vue'
import { useClipboard } from '@/composables/useClipboard'
import { platformPresets } from '@/config/platform-presets'
import { useI18n } from '@/i18n'
import { cliNames, useCliSetup } from '../homeConfig'
import type { skies } from './gateway'

const props = defineProps<{ sky: typeof skies[number], site: string }>()
const emit = defineEmits<{ close: [] }>()
const { t } = useI18n()
const { copyToClipboard } = useClipboard()
const base = import.meta.env.BASE_URL
const cli = computed(() => props.sky.cli)
const { platform, command, files } = useCliSetup(cli)
const multiple = computed(() => files.value.length > 1)
const back = useTemplateRef('back')
const copied = ref('')
const failed = ref(false)
function clearFeedback() {
  copied.value = ''
  failed.value = false
}
const { start: scheduleClear } = useTimeoutFn(clearFeedback, 2200, { immediate: false })
watch(command, clearFeedback)

onMounted(() => {
  if (document.activeElement?.matches('.sky:focus-visible')) back.value?.focus({ preventScroll: true })
})

async function copy(text: string) {
  failed.value = !(await copyToClipboard(text, false))
  copied.value = failed.value ? '' : text
  scheduleClear()
}
</script>

<template>
  <section
    class="setup-scene"
    aria-labelledby="setup-name"
  >
    <div class="setup-viewport">
      <div
        :key="sky.id"
        class="setup-spread"
      >
        <div class="setup-title">
          <button
            ref="back"
            type="button"
            class="return"
            @click="emit('close')"
          >
            <ChevronLeft /> {{ t('site.home.backHome') }}
          </button>
          <h2
            id="setup-name"
            aria-live="polite"
          >
            <span
              class="symbol"
              :style="{ maskImage: 'url(' + base + sky.icon + ')' }"
            />
            {{ sky.name }}
            <span class="protocol">{{ sky.method }}</span>
          </h2>
        </div>
        <div class="installation">
          <div class="step">
            <span aria-hidden="true">01</span>
            <h3>{{ t('site.home.installClient', { client: cliNames[cli] }) }}</h3>
            <label class="platform">
              <select
                v-model="platform[cli]"
                :aria-label="t('site.home.installMethod')"
              >
                <option
                  v-for="option in platformPresets[cli].options"
                  :key="option.value"
                  :value="option.value"
                >
                  {{ t(option.labelKey) }} · {{ t(option.hintKey) }}
                </option>
              </select>
              <ChevronDown />
            </label>
          </div>
          <div class="command">
            <span aria-hidden="true">$</span>
            <code>{{ command }}</code>
            <button
              type="button"
              class="copy"
              :title="t('common.copy') + ' ' + t('site.home.install')"
              :aria-label="t('common.copy') + ' ' + t('site.home.install')"
              @click="copy(command)"
            >
              <Check v-if="copied === command" />
              <Copy v-else />
            </button>
          </div>
        </div>
        <div class="instructions">
          <div class="step">
            <span aria-hidden="true">02</span>
            <h3>{{ t(multiple ? 'site.home.configureBoth' : 'site.home.configureOne') }}</h3>
          </div>
          <p>{{ t(multiple ? 'site.home.mergeBoth' : 'site.home.mergeOne', { site }) }}</p>
        </div>
        <div
          class="editor"
          role="group"
          :aria-label="t('site.home.configFiles')"
        >
          <div
            v-for="file in files"
            :key="file.path"
            class="example"
          >
            <div class="toolbar">
              <div class="file-path">
                <FolderOpen />
                <code>{{ file.path }}</code>
              </div>
              <button
                type="button"
                class="copy"
                :aria-label="t('site.home.copyConfig') + ' ' + file.path"
                :title="t('site.home.copyConfig')"
                @click="copy(file.content)"
              >
                <Check v-if="copied === file.content" />
                <Copy v-else />
                <span>{{ t(copied === file.content ? 'common.copied' : 'common.copy') }}</span>
              </button>
            </div>
            <CodeHighlight
              :code="file.content"
              :language="file.language"
              dense
            />
          </div>
        </div>
        <div class="step launch">
          <span aria-hidden="true">03</span>
          <h3>
            {{ t('site.home.runClient') }}
            <button
              type="button"
              :aria-label="t('site.home.copyLaunch') + ' ' + cli"
              :title="t('site.home.copyLaunch')"
              @click="copy(cli)"
            >
              <code>{{ cli }}</code>
              <Check v-if="copied === cli" />
              <Copy v-else />
            </button>
          </h3>
        </div>
      </div>
    </div>
    <div
      role="status"
      :class="{ 'sr-only': !failed }"
    >
      {{ failed ? t('ui.copyFailedPleaseCopyManually') : copied ? t('common.copied') : '' }}
    </div>
  </section>
</template>

<style scoped>
.setup-scene {
  position: absolute;
  z-index: 3;
  inset: 0;
  pointer-events: none;
  opacity: var(--guide, 0);
  color: #fbfcff;
  background: linear-gradient(90deg, #061323b5, #061323a8 38%, #06132380 44%, transparent 51%);
}
.setup-viewport {
  position: absolute;
  inset: max(82px, env(safe-area-inset-top) + 55px) 0 max(80px, env(safe-area-inset-bottom) + 52px);
  display: flex;
  align-items: center;
  transform: translateY(calc(18px * (1 - var(--guide, 0))));
}
.setup-spread {
  --text: clamp(14px, 1.13vw, 18px);
  --code: clamp(13px, 1.04vw, 16px);
  width: min(85%, 1230px);
  margin: 0 auto;
  max-height: 100%;
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-template-rows: repeat(4, auto);
  column-gap: clamp(54px, 9.2vw, 184px);
  row-gap: clamp(19px, 3.1vh, 38px);
  align-items: center;
  align-content: safe center;
  overflow-y: auto;
  scrollbar-width: thin;
  scrollbar-color: #ffffff50 transparent;
  pointer-events: auto;
  user-select: text;
  font-size: var(--text);
  text-shadow: 0 1px 12px #03091b45;
  padding: 6px;
  animation: surface .45s ease-out;
}
@keyframes surface {
  from { opacity: 0; transform: translateY(8px); }
  to { opacity: 1; transform: none; }
}
.setup-scene button, .setup-scene select { user-select: none; }
.setup-scene :is(h2, h3, select, button) { font-family: inherit; }
.setup-scene button, .setup-scene h2, .step, .platform, .command, .toolbar, .file-path {
  display: flex;
  align-items: center;
}
.setup-scene svg { flex-shrink: 0; width: 1.12em; height: 1.12em; }
.setup-scene button {
  justify-content: center;
  gap: .5em;
  color: #eff5ffdc;
  transition: background .2s, color .2s;
}
.setup-scene button:hover { color: white; }
.setup-scene button:focus-visible, .platform:focus-within {
  outline: 2px solid var(--tint);
  outline-offset: -2px;
}
.setup-title .return {
  margin: 0 0 .9em -.23em;
  gap: .25em;
  min-height: 36px;
  font-size: .92em;
}
.setup-scene h2 {
  gap: .23em;
  font-weight: 500;
  font-size: clamp(40px, 3.9vw, 68px);
  letter-spacing: -.05em;
  line-height: 1.16;
}
.symbol {
  width: .98em;
  height: .98em;
  mask: center / contain no-repeat;
  background: currentColor;
}
.protocol {
  margin-left: .42em;
  padding-left: .9em;
  border-left: 1px solid #ffffff4a;
  color: var(--tint);
  font-size: .34em;
  font-weight: 400;
  line-height: 1.33;
  letter-spacing: .015em;
}
.step { gap: .9em; }
.step > span { font: .82em var(--mono); letter-spacing: .06em; color: var(--tint); }
.step h3 { font-size: 1.09em; font-weight: 500; letter-spacing: 0; }
.platform { position: relative; margin-left: auto; color: #f6fbff; }
.platform select {
  cursor: pointer;
  appearance: none;
  background: none;
  font-size: .9em;
  padding: .54em 1.45em .54em .3em;
  text-align: right;
  color-scheme: dark;
  outline: none;
  field-sizing: content;
}
.platform option { color: white; background-color: #101b2c; }
.platform svg { position: absolute; right: 0; width: 1em; pointer-events: none; }
.command {
  gap: .75em;
  background: #06101e7a;
  border: 1px solid #ffffff38;
  border-radius: 10px;
  padding: .3em .3em .3em 1em;
  margin-top: .6em;
}
.command > span { color: var(--tint); }
.setup-scene code {
  font: var(--code)/1.6 var(--mono);
  white-space: pre-wrap !important;
  overflow-wrap: anywhere;
}
.command code { min-width: 0; --color-code-text: #f4f7fe; }
.copy { font-size: .94em; padding-inline: .8em; min-width: 38px; min-height: 38px; border-radius: 7px; }
.copy:hover { background: #ffffff14; }
.copy svg { width: 16px; height: 16px; }
.command .copy { margin-left: auto; }
.instructions p {
  margin: .6em 0 0 2.04em;
  line-height: 1.78;
  color: #f1f6ffdf;
  text-wrap: pretty;
}
.launch button {
  display: inline-flex;
  color: var(--tint);
  padding: .3em;
  border-radius: 5px;
}
.launch button:hover { background: #ffffff12; }
.launch code { font-size: .98em; }
.launch svg { width: .8em; height: .8em; }
.launch h3 {
  display: flex;
  gap: .14em;
  flex-wrap: wrap;
  align-items: center;
}
.editor {
  grid-area: 1 / 2 / 5 / 3;
  --pad: clamp(18px, 2vw, 30px);
  background: linear-gradient(120deg, #0a1526dd, #080f1ed4);
  backdrop-filter: blur(21px);
  border: 1px solid #ffffff3b;
  border-radius: 17px;
  box-shadow: inset 0 1px #ffffff0f;
  overflow: hidden;
  color: #edf4ff;
}
.toolbar {
  min-height: 3.15em;
  justify-content: space-between;
  border-bottom: 1px solid #ffffff24;
  padding-inline: var(--pad) calc(var(--pad) * .55);
  background: #ffffff06;
}
.example + .example { border-top: 1px solid #ffffff24; }
.file-path { font-size: var(--code); gap: .65em; color: var(--tint); }
.file-path svg { width: 1.2em; height: 1.2em; }
.setup-scene .editor :deep(pre) {
  color: #d4deef;
  font: var(--code)/1.54 var(--mono);
  padding: 1.17em var(--pad) 1.28em;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  border: 0;
}
.setup-scene .editor :deep(.hljs-attr), .setup-scene .editor :deep(.hljs-section) { color: var(--tint); }
.setup-scene .editor :deep(.hljs-string) { color: #eef4ff; }
.setup-scene .editor :deep(.hljs-placeholder) { color: #ffcf8b; font-style: normal; }
.setup-scene .editor :deep(.hljs-literal),
.setup-scene .editor :deep(.hljs-literal .hljs-keyword) { color: #adc5ff; }
.setup-scene .editor :deep(.hljs-punctuation) { color: #dae6fb; opacity: 1; }
.setup-scene [role="status"]:not(.sr-only) {
  position: absolute;
  inset: auto 50% 11% auto;
  transform: translateX(50%);
  padding: .68em 1em;
  font-size: 14px;
  color: white;
  background: #101928;
  border-radius: 8px;
}
@media (min-width: 1800px) {
  .setup-spread { width: min(79%, 1450px); }
}
@media (max-width: 1120px) {
  .setup-spread { width: 92%; column-gap: 7.2vw; }
  .step { gap: .67em; }
  .instructions p { margin-left: 1.75em; }
}
@media (max-height: 700px) {
  .setup-spread { row-gap: 14px; --code: 12px; --text: 14px; }
  .setup-title .return { margin-bottom: .35em; }
  .setup-scene .editor :deep(pre) { line-height: 1.42; padding-block: .72em .86em; }
  .toolbar { min-height: 38px; }
}
@media (max-width: 860px), (max-height: 540px) {
  .setup-viewport { inset-block: max(59px, env(safe-area-inset-top) + 50px) max(3.1% + 48px, env(safe-area-inset-bottom) + 48px); }
  .setup-scene { background: linear-gradient(#0813234f, #071525ba 30%, #080f1da6 72%, #09112050); }
  .setup-spread { width: min(92%, 570px); grid-template-columns: minmax(0, 1fr); row-gap: 15px; align-content: start; }
  .setup-title .return { margin-bottom: .3em; }
  .editor { grid-area: auto; }
  .instructions p { margin-top: .25em; line-height: 1.62; }
  .setup-scene .editor :deep(pre) { padding-block: .76em 1.15em; line-height: 1.55; }
}
@media (max-width: 650px) {
  .setup-viewport { bottom: max(2% + 46px, env(safe-area-inset-bottom) + 46px); }
}
@media (max-width: 540px) {
  .setup-spread { --code: 12px; row-gap: 12px; width: 94%; }
  .setup-scene h2 { font-size: clamp(31px, 8.7vw, 40px); }
  .setup-title .return { margin-bottom: .2em; }
  .editor { --pad: 14px; border-radius: 12px; }
  .platform select { font-size: 12px; }
  .step h3 { font-size: 14.5px; }
  .instructions p { font-size: 13px; }
  .command { gap: .48em; margin-top: .25em; padding-left: .81em; }
}
@media (max-width: 395px) {
  .toolbar .copy span { display: none; }
  .step { flex-wrap: wrap; gap: .14em .52em; }
  .instructions p { margin-left: 1.66em; }
}
@media (max-height: 540px) {
  .setup-viewport { bottom: max(45px, env(safe-area-inset-bottom) + 40px); }
  .setup-spread { width: min(91%, 660px); row-gap: 12px; }
}
@media (prefers-reduced-motion: reduce) {
  .setup-spread { animation: none; }
}
</style>

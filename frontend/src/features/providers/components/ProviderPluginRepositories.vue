<template>
  <Dialog
    v-model="open"
    :title="t('plugins.repositories')"
    size="md"
  >
    <form
      class="space-y-3"
      @submit.prevent="add"
    >
      <label class="grid gap-1.5 text-sm font-medium">
        {{ t('plugins.repositoryUrl') }}
        <Input
          v-model="url"
          required
          type="url"
          placeholder="https://github.com/owner/repo"
          :disabled="saving"
        />
      </label>
      <p
        v-if="submitError"
        role="alert"
        class="text-sm text-destructive"
      >
        {{ submitError }}
      </p>
      <Button
        type="submit"
        size="sm"
        :disabled="saving || !url.trim()"
      >
        <LoaderCircle
          v-if="saving"
          class="h-4 w-4 animate-spin"
        />
        {{ t('plugins.addRepository') }}
      </Button>
    </form>
    <div class="mt-5 border-t border-border pt-4">
      <h3 class="mb-2 text-sm font-medium">
        {{ t('plugins.registeredRepositories') }}
      </h3>
      <p
        v-if="loading"
        role="status"
        class="text-sm text-muted-foreground"
      >
        {{ t('plugins.loading') }}
      </p>
      <p
        v-else-if="listError"
        role="alert"
        class="text-sm text-destructive"
      >
        {{ listError }}
      </p>
      <p
        v-else-if="!repositories.length"
        class="text-sm text-muted-foreground"
      >
        {{ t('plugins.noRepositories') }}
      </p>
      <ul
        v-else
        class="space-y-1"
      >
        <li
          v-for="repo in repositories"
          :key="repo.url"
          class="break-all text-sm"
        >
          {{ repo.url }}
        </li>
      </ul>
    </div>
  </Dialog>
</template>

<script setup lang="ts">
import { ref } from 'vue'
import { LoaderCircle } from 'lucide-vue-next'
import { Button, Dialog, Input } from '@/components/ui'
import { useI18n } from '@/i18n'
import { parseApiError } from '@/utils/errorParser'
import { addPluginRepository, listPluginRepositories, type PluginRepository } from '@/api/providerPlugins'

const emit = defineEmits<{ registered: [] }>()
const { t } = useI18n()
const open = ref(false)
const url = ref('')
const saving = ref(false)
const loading = ref(false)
const submitError = ref('')
const listError = ref('')
const repositories = ref<PluginRepository[]>([])

async function show() {
  open.value = true
  if (loading.value) return
  loading.value = true
  listError.value = ''
  submitError.value = ''
  try {
    repositories.value = await listPluginRepositories()
  } catch (err) {
    listError.value = parseApiError(err, t('plugins.error'))
  } finally {
    loading.value = false
  }
}

async function add() {
  const value = url.value.trim()
  if (saving.value || !value) return
  saving.value = true
  submitError.value = ''
  try {
    await addPluginRepository(value)
    url.value = ''
    open.value = false
    emit('registered')
  } catch (err) {
    submitError.value = parseApiError(err, t('plugins.error'))
  } finally {
    saving.value = false
  }
}

defineExpose({ show })
</script>

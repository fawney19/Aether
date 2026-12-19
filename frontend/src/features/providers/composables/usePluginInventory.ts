import { computed, ref, shallowRef } from 'vue'
import { listProviderPlugins, type ProviderPlugin } from '@/api/providerPlugins'
import { useI18n } from '@/i18n'
import { useAuthStore } from '@/stores/auth'
import client from '@/api/client'
import { parseApiError } from '@/utils/errorParser'

/** Only a successful list read can authorize the next change. Retain the last
 * snapshot for display if the host accepted a write but the reload failed. */
export function usePluginInventory() {
  const { t } = useI18n()
  const auth = useAuthStore()
  const snapshot = shallowRef<ProviderPlugin[]>()
  const plugins = computed(() => snapshot.value ?? [])
  const loaded = computed(() => snapshot.value !== undefined)
  const busy = ref(false)
  const listError = ref('')
  const actionError = ref('')
  const canManage = computed(() => auth.canOperateAdmin && loaded.value && !listError.value && !busy.value)

  async function reload() {
    try {
      snapshot.value = await listProviderPlugins()
      listError.value = ''
    } catch (err) {
      listError.value = parseApiError(err, t('plugins.error'))
    }
  }

  async function refreshInstalled() {
    if (busy.value) return
    busy.value = true
    actionError.value = ''
    try {
      await reload()
    } finally {
      busy.value = false
    }
  }

  async function change(action: () => Promise<void>, confirm?: () => Promise<boolean>) {
    if (!canManage.value) return
    const current = client.captureSession()
    const owner = auth.user?.id
    busy.value = true
    actionError.value = ''
    try {
      if (confirm && !await confirm()) return
      if (!current() || !auth.canOperateAdmin || auth.user?.id !== owner) return
      await action()
      if (current()) await reload()
    } catch (err) {
      if (current()) actionError.value = parseApiError(err, t('plugins.error'))
    } finally {
      busy.value = false
    }
  }

  return { plugins, loaded, busy, canManage, listError, actionError, refreshInstalled, change }
}

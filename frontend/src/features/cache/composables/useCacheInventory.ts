import { shallowRef } from 'vue'
import { modelMappingCacheApi, redisCacheApi, type ModelMappingCacheStats, type RedisCacheCategoriesResponse } from '@/api/cache'
import { useLatestRequest } from '@/composables/useLatestRequest'
import { useToast } from '@/composables/useToast'
import { log } from '@/utils/logger'
import { useI18n } from '@/i18n'

export function useCacheInventory() {
  const { locale } = useI18n()
  const { error: showError } = useToast()
  const modelMappingStats = shallowRef<ModelMappingCacheStats | null>(null)
  const redisCacheData = shallowRef<RedisCacheCategoriesResponse | null>(null)
  const { loading: inventoryLoading, run } = useLatestRequest()

  function onFailure(error: unknown) {
    showError(locale.value === 'zh-CN' ? '读取缓存分类失败，请重试' : 'Could not load cache inventory. Try again.')
    log.error('Cache inventory unavailable', error)
  }

  function refreshInventory() {
    return run(async signal => {
      let redis: RedisCacheCategoriesResponse | undefined
      let error: unknown
      try {
        redis = await redisCacheApi.getCategories(true, signal)
      } catch (err) {
        error = err
      }
      signal.throwIfAborted()
      // An older gateway or a failed diagnostics read should not hide the mappings.
      let mappings = redis?.model_mapping
      if (!mappings) {
        try {
          mappings = await modelMappingCacheApi.getStats(signal)
        } catch (err) {
          error ??= err
        }
      }
      return { redis, mappings, error }
    }, ({ redis, mappings, error }) => {
      if (redis) redisCacheData.value = redis
      if (mappings) modelMappingStats.value = mappings
      if (error) onFailure(error)
    }, onFailure)
  }
  return { inventoryLoading, redisCacheData, modelMappingStats, refreshInventory }
}

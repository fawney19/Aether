import { computed, ref } from 'vue'
import { getProviderOptions, type ProviderOption } from '@/api/endpoints/providers'
import { getGlobalModelOptions, type GlobalModelOption } from '@/api/globalModels'
import { adminApi } from '@/api/admin'

export function useUserAccessControlOptions() {
  const providers = ref<ProviderOption[]>([])
  const globalModels = ref<GlobalModelOption[]>([])
  const apiFormats = ref<Array<{ value: string; label: string }>>([])

  const providerOptions = computed(() =>
    providers.value.map((provider) => ({
      value: provider.id,
      label: provider.name,
    })),
  )
  const apiFormatOptions = computed(() =>
    apiFormats.value.map((format) => ({
      value: format.value,
      label: format.label,
    })),
  )
  const modelOptions = computed(() =>
    globalModels.value.map((model) => ({
      value: model.name,
      label: model.name,
    })),
  )

  async function loadAccessControlOptions(): Promise<void> {
    const [providersResponse, modelsData, formatsData] = await Promise.all([
      getProviderOptions(),
      getGlobalModelOptions({ activeOnly: true }),
      adminApi.getApiFormats(),
    ])
    providers.value = providersResponse
    globalModels.value = modelsData
    apiFormats.value = formatsData.formats || []
  }

  return {
    providers,
    globalModels,
    apiFormats,
    providerOptions,
    apiFormatOptions,
    modelOptions,
    loadAccessControlOptions,
  }
}

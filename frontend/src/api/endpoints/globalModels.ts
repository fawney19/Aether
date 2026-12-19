import { readCatalogPages } from '../catalogPages'
import { completedBatch, deleteInBatches, idBatches, validateAssignment } from '../batches'
import client from '@/api/client'
import { buildCacheKey, cachedRequest, dedupedRequest } from '@/utils/cache'
import type {
  AssignModelToProvidersResult,
  DeleteGlobalModelsResult,
  GlobalModelCreate,
  GlobalModelUpdate,
  GlobalModelResponse,
  GlobalModelWithStats,
  GlobalModelListResponse,
  ModelCatalogProviderDetail,
  ModelRoutingPreviewResponse,
} from './types'

// 重新导出路由相关类型供外部使用
export type {
  GlobalModelResponse,
  RoutingKeyInfo,
  RoutingEndpointInfo,
  RoutingModelMapping,
  RoutingProviderInfo,
  ModelRoutingPreviewResponse,
} from './types'

export type GlobalModelOption = Pick<GlobalModelResponse, 'id' | 'name' | 'display_name' | 'is_active'>

export function getGlobalModelOptions(
  options: { activeOnly?: boolean; isCurrent?: () => boolean } = {},
): Promise<GlobalModelOption[]> {
  return readCatalogPages<GlobalModelOption>(1000, async (skip, limit) => {
    const params = { view: 'options', skip, limit, ...(options.activeOnly ? { is_active: true } : {}) }
    const { data } = await client.get<{ models: GlobalModelOption[]; total: number }>(
      '/api/admin/models/global', { params },
    )
    return { items: data.models, total: data.total }
  }, options.isCurrent)
}

/**
 * 获取 GlobalModel 列表
 */
interface GlobalModelListOptions {
  all?: boolean
  isCurrent?: () => boolean
  cacheTtlMs?: number
}

export async function getGlobalModels(params?: {
  skip?: number
  limit?: number
  is_active?: boolean
  search?: string
}, options: GlobalModelListOptions = {}): Promise<GlobalModelListResponse> {
  const cacheTtlMs = options.cacheTtlMs ?? 0
  if (options.all) {
    if (params?.limit != null || params?.skip != null) throw new Error('Unexpected page bounds for all models')
    const models = await readCatalogPages(1000, async (skip, limit) => {
      const page = await getGlobalModels({ ...params, skip, limit }, { cacheTtlMs })
      return { items: page.models, total: page.total }
    }, options.isCurrent)
    return { models, total: models.length }
  }
  const key = buildCacheKey('global-models:list', params as Record<string, unknown> | undefined)
  return cachedRequest(
    key,
    async () => {
      const response = await client.get<GlobalModelListResponse>('/api/admin/models/global', { params })
      return response.data
    },
    cacheTtlMs,
  )
}

/**
 * 获取单个 GlobalModel 详情
 */
export async function getGlobalModel(id: string): Promise<GlobalModelWithStats> {
  return dedupedRequest(`global-models:detail:${id}`, async () => {
    const response = await client.get<GlobalModelWithStats>(`/api/admin/models/global/${id}`)
    return response.data
  })
}

/**
 * 创建 GlobalModel
 */
export async function createGlobalModel(data: GlobalModelCreate): Promise<GlobalModelResponse> {
  const response = await client.post<GlobalModelResponse>('/api/admin/models/global', data)
  return response.data
}

/**
 * 更新 GlobalModel
 */
export async function updateGlobalModel(
  id: string,
  data: GlobalModelUpdate
): Promise<GlobalModelResponse> {
  const response = await client.patch<GlobalModelResponse>(`/api/admin/models/global/${id}`, data)
  return response.data
}

/**
 * 删除 GlobalModel
 */
export async function deleteGlobalModel(
  id: string,
  force: boolean = false
): Promise<void> {
  await client.delete(`/api/admin/models/global/${id}`, { params: { force } })
}

export async function batchDeleteGlobalModels(
  ids: string[],
  onDeleted?: (deleted: string[]) => void,
): Promise<DeleteGlobalModelsResult> {
  return deleteInBatches(ids, async batch => {
    const { data } = await client.post<DeleteGlobalModelsResult>('/api/admin/models/global/batch-delete', { ids: batch })
    return data
  }, onDeleted)
}

export async function batchAssignToProviders(
  globalModelId: string,
  data: { provider_ids: string[]; create_models: boolean },
): Promise<AssignModelToProvidersResult> {
  const success: AssignModelToProvidersResult['success'] = []
  const errors: AssignModelToProvidersResult['errors'] = []
  for (const providerIds of idBatches(data.provider_ids)) {
    const response = await client.post<AssignModelToProvidersResult>(
      `/api/admin/models/global/${globalModelId}/assign-to-providers`,
      { provider_ids: providerIds, create_models: data.create_models },
    )
    validateAssignment(providerIds, 'provider_id', response.data)
    success.push(...response.data.success)
    errors.push(...response.data.errors)
  }
  return {
    success, errors, total_success: success.length, total_errors: errors.length,
    batch: completedBatch(data.provider_ids.length, success.length, errors.length),
  }
}

/**
 * 获取 GlobalModel 的所有关联提供商（包括非活跃的）
 */
export async function getGlobalModelProviders(globalModelId: string): Promise<{
  providers: ModelCatalogProviderDetail[]
  total: number
}> {
  return dedupedRequest(`global-models:providers:${globalModelId}`, async () => {
    const response = await client.get<{ providers: ModelCatalogProviderDetail[]; total: number }>(
      `/api/admin/models/global/${globalModelId}/providers`
    )
    return response.data
  })
}

/**
 * 获取 GlobalModel 的请求链路预览
 */
export async function getGlobalModelRoutingPreview(
  globalModelId: string
): Promise<ModelRoutingPreviewResponse> {
  const response = await client.get<ModelRoutingPreviewResponse>(
    `/api/admin/models/global/${globalModelId}/routing`
  )
  return response.data
}

import { readCatalogPages } from '../catalogPages'
import { completedBatch, deleteInBatches, idBatches, validateAssignment, type DeletionResult } from '../batches'
import client from '../client'
import type {
  Model,
  ModelCreate,
  ModelUpdate,
  ModelCatalogResponse,
  ProviderAvailableSourceModelsResponse,
  ImportFromUpstreamResponse,
  AssignModelsToProviderResult,
} from './types'

/**
 * 获取 Provider 的所有模型
 */
export async function getProviderModels(
  providerId: string,
  params?: {
    is_active?: boolean
    skip?: number
    limit?: number
  }
): Promise<Model[]> {
  const fetchPage = async (skip?: number, limit?: number) => {
    const response = await client.get<Model[]>(`/api/admin/providers/${providerId}/models`, {
      params: { ...params, skip, limit },
    })
    return response.data
  }
  if (params?.skip != null || params?.limit != null) return fetchPage(params.skip, params.limit)
  // A larger limit silently falls back to 100 on the gateway.
  const rows = await readCatalogPages(500, async (skip, limit) => ({ items: await fetchPage(skip, limit) }))
  if (rows.length > 500) {
    rows.sort((a, b) => a.provider_model_name < b.provider_model_name ? -1
      : a.provider_model_name > b.provider_model_name ? 1 : a.id.localeCompare(b.id))
  }
  return rows
}

/**
 * 创建模型
 */
export async function createModel(
  providerId: string,
  data: ModelCreate
): Promise<Model> {
  const response = await client.post<Model>(`/api/admin/providers/${providerId}/models`, data)
  return response.data
}

/**
 * 获取模型详情
 */
export async function getModel(
  providerId: string,
  modelId: string
): Promise<Model> {
  const response = await client.get<Model>(`/api/admin/providers/${providerId}/models/${modelId}`)
  return response.data
}

/**
 * 更新模型
 */
export async function updateModel(
  providerId: string,
  modelId: string,
  data: ModelUpdate
): Promise<Model> {
  const response = await client.patch<Model>(`/api/admin/providers/${providerId}/models/${modelId}`, data)
  return response.data
}

/**
 * 删除模型
 */
export async function deleteModel(
  providerId: string,
  modelId: string
): Promise<{ message: string }> {
  const response = await client.delete<{ message: string }>(`/api/admin/providers/${providerId}/models/${modelId}`)
  return response.data
}

/**
 * 批量创建模型
 */
export async function batchCreateModels(
  providerId: string,
  modelsData: ModelCreate[]
): Promise<Model[]> {
  const response = await client.post<Model[]>(`/api/admin/providers/${providerId}/models/batch`, modelsData)
  return response.data
}

/**
 * 获取统一模型目录
 */
export async function getModelCatalog(): Promise<ModelCatalogResponse> {
  const response = await client.get<ModelCatalogResponse>('/api/admin/models/catalog')
  return response.data
}

/**
 * 获取 Provider 支持的统一模型列表
 */
export async function getProviderAvailableSourceModels(
  providerId: string
): Promise<ProviderAvailableSourceModelsResponse> {
  const response = await client.get<ProviderAvailableSourceModelsResponse>(`/api/admin/providers/${providerId}/available-source-models`)
  return response.data
}

/**
 * 批量为 Provider 关联 GlobalModels
 */
export async function batchAssignModelsToProvider(
  providerId: string,
  globalModelIds: string[]
): Promise<AssignModelsToProviderResult> {
  const success: AssignModelsToProviderResult['success'] = []
  const errors: AssignModelsToProviderResult['errors'] = []
  for (const ids of idBatches(globalModelIds)) {
    const response = await client.post<AssignModelsToProviderResult>(
      `/api/admin/providers/${providerId}/assign-global-models`,
      { global_model_ids: ids }
    )
    validateAssignment(ids, 'global_model_id', response.data)
    success.push(...response.data.success)
    errors.push(...response.data.errors)
  }
  return { success, errors, batch: completedBatch(globalModelIds.length, success.length, errors.length) }
}

export interface ProviderModelMappingId {
  provider_id: string
  model_id: string
}

export async function deleteProviderModelMappings(
  items: ProviderModelMappingId[],
  onDeleted?: (ids: string[]) => void,
) {
  const owners = new Map<string, string>()
  const ids = items.map(({ provider_id, model_id }) => {
    const id = model_id.trim()
    const owner = provider_id.trim()
    if (!id || !owner || (owners.has(id) && owners.get(id) !== owner)) {
      throw new Error('Invalid provider model mapping')
    }
    owners.set(id, owner)
    return id
  })
  return deleteInBatches(ids, async chunk => {
    const response = await client.post<DeletionResult>('/api/admin/provider-models/batch-delete', {
      items: chunk.map(id => ({ provider_id: owners.get(id), model_id: id })),
    })
    return response.data
  }, onDeleted)
}

/**
 * 从上游提供商导入模型
 * @param providerId 提供商 ID
 * @param modelIds 模型 ID 列表
 * @param options 可选配置
 * @param options.tiered_pricing 阶梯计费配置
 * @param options.price_per_request 按次计费价格
 */
export async function importModelsFromUpstream(
  providerId: string,
  modelIds: string[],
  options?: {
    tiered_pricing?: object
    price_per_request?: number
  }
): Promise<ImportFromUpstreamResponse> {
  const response = await client.post<ImportFromUpstreamResponse>(
    `/api/admin/providers/${providerId}/import-from-upstream`,
    {
      model_ids: modelIds,
      ...options
    }
  )
  return response.data
}

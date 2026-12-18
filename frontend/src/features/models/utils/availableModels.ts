import { meApi } from '@/api/me'
import type { PublicGlobalModel } from '@/api/publicModels'
import { supportsEmbedding, supportsRerank } from './modelCatalogHelpers'

// Both the model picker and the catalog use the signed-in account's catalog.
// A page may be smaller than requested. Advance by the actual number returned.
export async function availableModels(signal?: AbortSignal): Promise<PublicGlobalModel[]> {
  const records = new Map<string, PublicGlobalModel>()
  let skip = 0
  let total: number | undefined
  do {
    signal?.throwIfAborted()
    const page = await meApi.getAvailableModels({ skip, limit: 1000 }, signal)
    signal?.throwIfAborted()
    if (!Array.isArray(page.models) || !Number.isInteger(page.total) || page.total < 0) {
      throw new Error('Invalid model catalog')
    }
    total = page.total
    const before = records.size
    for (const model of page.models) {
      if (!model.id || !model.name) throw new Error('Invalid model identifiers')
      records.set(model.id, model)
    }
    if (records.size === before && skip < total) throw new Error('Incomplete model catalog')
    skip += page.models.length
  } while (skip < total)
  return [...records.values()]
}

export function canConfigureAgent(model: PublicGlobalModel) {
  return model.is_active && !supportsEmbedding(model) && !supportsRerank(model)
}

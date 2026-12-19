import { CanceledError } from 'axios'
import client from './client'

export interface BatchSummary {
  total: number
  succeeded: number
  failed: number
  skipped: number
  uncertain: number
}

export interface BatchResponse {
  batch?: BatchSummary
}

export interface DeletionResult extends BatchResponse {
  success_count: number
  failed_count?: number
  failed: Array<{ id: string; error: string }>
}

/** Deduplicate before splitting, and never send a later chunk as a new user. */
export function* idBatches(ids: string[]) {
  const current = client.captureSession()
  const unique = [...new Set(ids.map(id => id.trim()).filter(Boolean))]
  const limit = 100
  for (let offset = 0; offset < unique.length; offset += limit) {
    if (!current()) throw new CanceledError('Session changed')
    yield unique.slice(offset, offset + limit)
  }
}

export function completedBatch(total: number, succeeded: number, failed: number): BatchSummary {
  const skipped = total - succeeded - failed
  if (skipped < 0) throw new Error('Inconsistent batch result')
  return { total, succeeded, failed, skipped, uncertain: 0 }
}

function matchesBatch(batch: BatchSummary | undefined, total: number, succeeded: number, failed: number) {
  return !batch || (
    batch.total === total && batch.succeeded === succeeded && batch.failed === failed
    && batch.skipped === 0 && batch.uncertain === 0
  )
}

/** A missing, duplicate or unrelated result cannot confirm a change. */
export function validateAssignment<Key extends 'global_model_id' | 'provider_id'>(
  ids: string[],
  key: Key,
  result: BatchResponse & {
    success: Array<Record<Key, string> & { provider_model_id: string }>
    errors: Array<Record<Key, string>>
    total_success?: number
    total_errors?: number
  },
) {
  const pending = new Set(ids)
  if (result.success.some(row => !row.provider_model_id || !pending.delete(row[key]))
    || result.errors.some(row => !pending.delete(row[key]))
    || pending.size
    || (result.total_success != null && result.total_success !== result.success.length)
    || (result.total_errors != null && result.total_errors !== result.errors.length)
    || !matchesBatch(result.batch, ids.length, result.success.length, result.errors.length)) {
    throw new Error('Inconsistent assignment result')
  }
}

/** Publish only confirmed successes. A partial result must leave failed items selected. */
export async function deleteInBatches(
  ids: string[],
  send: (ids: string[]) => Promise<DeletionResult>,
  onDeleted?: (deleted: string[]) => void,
) {
  const failed: DeletionResult['failed'] = []
  let succeeded = 0
  for (const chunk of idBatches(ids)) {
    const data = await send(chunk)
    const failures = new Set(data.failed.map(row => row.id))
    const deleted = chunk.filter(id => !failures.has(id))
    if (deleted.length !== data.success_count || chunk.length - deleted.length !== data.failed.length
      || (data.failed_count != null && data.failed_count !== failures.size)
      || !matchesBatch(data.batch, chunk.length, deleted.length, failures.size)) {
      throw new Error('Inconsistent deletion result')
    }
    succeeded += deleted.length
    failed.push(...data.failed)
    if (deleted.length) onDeleted?.(deleted)
  }
  return {
    success_count: succeeded, failed_count: failed.length, failed,
    batch: completedBatch(ids.length, succeeded, failed.length),
  }
}

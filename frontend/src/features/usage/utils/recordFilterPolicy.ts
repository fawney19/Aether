import type { FilterStatusValue, UsageRecord } from '../types'

export function isUserLocalOnlyRecordStatus(status: FilterStatusValue): boolean {
  // Legacy gateways only return one unfiltered page for these conditions.
  return status === 'has_retry'
    || status === 'has_fallback'
    || status === 'has_skipped_candidate'
}

/** The console requests attempt filters up front and checks pagination.filters_applied. */
export function recordStatusFilter(status: FilterStatusValue, supportsAttemptFilters: boolean) {
  const selected = status === '__all__' ? undefined : status
  return {
    query: selected,
    request: !supportsAttemptFilters && isUserLocalOnlyRecordStatus(status) ? undefined : selected,
  }
}

export function shouldUseServerUserRecordFilters(input: {
  search: string
  model?: string
  apiKeyId?: string
  apiFormat: string
  status: FilterStatusValue
}): boolean {
  if (isUserLocalOnlyRecordStatus(input.status)) return false

  return input.search.trim().length > 0
    || (!!input.model && input.model !== '__all__')
    || !!input.apiKeyId
    || input.apiFormat !== '__all__'
    || input.status !== '__all__'
}

export function isUnknownUsageLabel(value: unknown): boolean {
  if (typeof value !== 'string') return false
  const normalized = value.trim().toLowerCase()
  return normalized === 'unknown' || normalized === 'unknow'
}

export function hasUnknownModelOrProvider(record: UsageRecord): boolean {
  if (isUnknownUsageLabel(record.model)) return true
  if (isUnknownUsageLabel(record.provider)) return true
  return false
}

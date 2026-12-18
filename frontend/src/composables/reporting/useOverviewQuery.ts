import { computed, inject, provide, ref, type ComputedRef, type InjectionKey } from 'vue'
import { useRoute, useRouter, type LocationQueryRaw } from 'vue-router'
import type { OverviewQuery, OverviewRange } from '@/api/overview'
import { isTimezone } from '@/utils/dateRange'
import { presetRange, queryString, rangeFromQuery, rangeQuery } from '@/utils/reporting/query'

interface OverviewRangeContext {
  rolling: boolean
  range: ComputedRef<OverviewRange>
  relativePreset: ComputedRef<string | null>
  refreshRange: () => void
}
const overviewRangeKey: InjectionKey<OverviewRangeContext> = Symbol('overview-range')
const relativePresets = ['today', 'last1hour', 'last24hours', 'last7days', 'last30days', 'last90days']

export function useOverviewQuery(defaultPreset = 'last7days', options: { rolling?: boolean } = {}) {
  const route = useRoute()
  const router = useRouter()
  const inheritedRange = inject(overviewRangeKey, null)
  const rolling = inheritedRange?.rolling ?? options.rolling ?? false
  const initialRange = presetRange(defaultPreset)
  const refreshedAt = ref(Date.parse(initialRange.to))
  const relativePreset = inheritedRange?.relativePreset ?? computed(() => {
    if (!rolling) return null
    const selected = queryString(route.query, 'relative_preset')
    if (relativePresets.includes(selected)) return selected
    if (['from', 'to', 'start_date', 'end_date'].some(key => queryString(route.query, key))) return null
    const legacyPreset = queryString(route.query, 'preset')
    return legacyPreset ? relativePresets.includes(legacyPreset) ? legacyPreset : null : defaultPreset
  })
  const range = inheritedRange?.range ?? computed(() => {
    if (!relativePreset.value) return rangeFromQuery(route.query, initialRange)
    const timezone = queryString(route.query, 'timezone') || initialRange.timezone
    const selectedAt = Date.parse(queryString(route.query, 'to'))
    return presetRange(relativePreset.value, isTimezone(timezone) ? timezone : initialRange.timezone,
      new Date(Math.max(refreshedAt.value, Number.isFinite(selectedAt) ? selectedAt : 0)))
  })
  const refreshRange = inheritedRange?.refreshRange ?? (() => {
    if (relativePreset.value) refreshedAt.value = Date.now()
  })
  provide(overviewRangeKey, { rolling, range, relativePreset, refreshRange })
  const query = computed<OverviewQuery>(() => {
    const value: OverviewQuery = { ...range.value }
    const textKeys = ['user_id', 'api_key_id', 'request_type', 'credential_owner_id', 'attribution_kind', 'model', 'provider_id', 'api_format', 'endpoint_kind', 'status', 'search', 'account_status', 'usage_status', 'sort', 'group_by', 'amount_basis'] as const
    for (const key of textKeys) {
      const text = queryString(route.query, key)
      if (text) value[key] = text
    }
    for (const key of ['is_stream', 'has_format_conversion'] as const) {
      const text = queryString(route.query, key)
      if (text === 'true' || text === 'false') value[key] = text === 'true'
    }
    for (const key of ['limit', 'offset', 'slow_threshold_ms'] as const) {
      const text = queryString(route.query, key)
      if (text && Number.isFinite(Number(text))) value[key] = Math.max(0, Math.floor(Number(text)))
    }
    value.order = queryString(route.query, 'order') === 'asc' ? 'asc' : 'desc'
    const granularity = queryString(route.query, 'granularity')
    value.granularity = granularity === 'hour' ? 'hour' : granularity === 'day' ? 'day'
      : Date.parse(range.value.to) - Date.parse(range.value.from) <= 48 * 3_600_000 ? 'hour' : 'day'
    return value
  })
  // Advancing a relative window is a refresh of the same selection, not a new filter scope.
  const scopeKey = computed(() => JSON.stringify(relativePreset.value
    ? { ...query.value, from: undefined, to: undefined, relative_preset: relativePreset.value }
    : query.value))
  function patch(values: LocationQueryRaw, push = false) {
    const next = { ...route.query, start_date: undefined, end_date: undefined, preset: undefined, tz_offset_minutes: undefined, ...rangeQuery(range.value), relative_preset: relativePreset.value || undefined, ...values }
    return router[push ? 'push' : 'replace']({ query: next })
  }
  function setRange(value: OverviewRange, preset?: string) {
    return patch({ ...rangeQuery(value), relative_preset: rolling && preset && relativePresets.includes(preset) ? preset : undefined, offset: undefined })
  }
  function link(path: string, filters: LocationQueryRaw = {}) {
    return { path, query: { ...rangeQuery(range.value), ...filters } }
  }
  return { route, router, range, query, relativePreset, scopeKey, refreshRange, patch, setRange, link }
}

import type { ProviderWithEndpointsSummary } from '@/api/endpoints'
import type { RoutingSchedulingMode } from '@/types/routing'
import type { ProviderFilter } from '@/features/providers/utils/providerReadiness'
import type { Pagination } from '../../shared/ServerTable'

export type Provider = ProviderWithEndpointsSummary

export interface ProviderEntry {
  provider: Provider
  included: boolean | null
  rank: number
  dragClass: string
  billing: {
    loading: boolean
    balance: string | null
    breakdown: { balance: number; points: number; currency: string } | null
    error?: string
    expired?: string
    checkIn: { success: boolean | null; message: string } | null
    extra: { label: string; value: string; tooltip?: string; countdown?: string }[]
  } | null
}

export interface DirectoryModel {
  group: {
    groups: { id: string; name: string; isDefault: boolean; enabled: boolean }[]
    selected: string
    changeGroup: (id: string) => void
    createGroup: () => void
    editGroup: () => void
    openDefault: () => void
    retry: () => Promise<void>
    save: () => Promise<boolean>
    discard: () => Promise<void>
    busy: boolean
    saving: boolean
    dirty: boolean
    enabled?: boolean
    failed: boolean
    mode: RoutingSchedulingMode
  }
  count: number
  rows: ProviderEntry[]
  counts: Record<ProviderFilter, number>
  requestedId: string
  selectedId: string
  select: (id: string) => void
  canChange: boolean
  routingReady: boolean
  activeScope: 'selected' | 'all' | null
  modelNames: string[]
  editContext: string
  loading: boolean
  failed: boolean
  stale: boolean
  reload: () => Promise<void>
  query: string
  state: ProviderFilter
  format: string
  formats: { value: string; label: string }[]
  filters: (query: string, state: ProviderFilter, format: string) => void
  reset: () => void
  pages: Pagination
  create: () => void
  batch: () => void
  inspect: (id: string, action?: 'endpoints' | 'credentials' | 'models' | 'model-list' | 'key-list') => void
  edit: (provider: Provider) => void
  ops: (provider: Provider) => void
  toggle: (provider: Provider) => void
  remove: (provider: Provider) => void
  note: (provider: Provider, text: string) => Promise<boolean>
  include: (id: string, next: boolean) => void
  priority: (id: string, next: number) => void
  drag: (id: string, event: PointerEvent) => void
  reorder: (id: string, event: KeyboardEvent) => void
}

import { inject, onScopeDispose, provide, watch, type InjectionKey } from 'vue'
import type { ProviderWithEndpointsSummary } from '@/api/endpoints'
import { useProviderBalance } from './useProviderBalance'

type BalanceProvider = Pick<ProviderWithEndpointsSummary, 'id' | 'ops_configured'>
type SchedulingBalance = ReturnType<typeof useProviderBalance> & {
  register: (provider: BalanceProvider) => void
}

const schedulingBalanceKey: InjectionKey<SchedulingBalance> = Symbol('scheduling-provider-balance')

/** Share one balance request/cache across the model configurations in this workspace. */
export function provideSchedulingProviderBalance(revision?: () => number) {
  const balance = useProviderBalance()
  const providers = new Set<string>()
  let timer: ReturnType<typeof setTimeout> | undefined
  const queued = new Set<string>()
  let loading = false
  let disposed = false

  async function flush() {
    timer = undefined
    if (loading || disposed || !queued.size) return
    const batch = [...queued].map(id => ({ id, ops_configured: true }))
    queued.clear()
    loading = true
    try {
      await balance.loadBalances(batch, false)
    } finally {
      loading = false
      if (!disposed && queued.size) schedule()
    }
  }

  function schedule() {
    if (timer === undefined && !loading && !disposed) timer = setTimeout(() => { void flush() }, 80)
  }

  function register(provider: BalanceProvider) {
    if (disposed) return
    if (!provider.ops_configured) {
      if (!providers.delete(provider.id)) return
      queued.delete(provider.id)
      balance.removeBalance(provider.id)
      return
    }
    if (providers.has(provider.id)) return
    providers.add(provider.id)
    queued.add(provider.id)
    schedule()
  }

  if (revision) {
    watch(revision, () => {
      if (providers.size === 0) return
      queued.clear()
      for (const id of providers) queued.add(id)
      schedule()
    })
  }
  onScopeDispose(() => {
    disposed = true
    if (timer !== undefined) clearTimeout(timer)
    providers.clear()
    queued.clear()
  })
  provide(schedulingBalanceKey, { ...balance, register })
}

export function useSchedulingProviderBalance() {
  return inject(schedulingBalanceKey, null)
}

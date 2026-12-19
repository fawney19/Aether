import { getCurrentScope, onScopeDispose, ref } from 'vue'

/** Keep the latest read for one view. Even a transport ignoring abort cannot
 * publish stale data, errors or loading state after navigation. */
export function useLatestRequest() {
  const loading = ref(false)
  let current: AbortController | undefined
  let disposed = false

  function cancel() {
    current?.abort()
    current = undefined
    loading.value = false
  }

  if (getCurrentScope()) {
    onScopeDispose(() => {
      disposed = true
      cancel()
    })
  }

  async function run<T>(
    read: (signal: AbortSignal) => Promise<T>,
    commit: (result: T) => void,
    onError: (error: unknown) => void,
  ): Promise<void> {
    if (disposed) return
    current?.abort()
    const request = new AbortController()
    current = request
    loading.value = true
    try {
      const result = await read(request.signal)
      if (current === request) commit(result)
    } catch (error) {
      if (current === request) onError(error)
    } finally {
      if (current === request) {
        current = undefined
        loading.value = false
      }
    }
  }

  return { loading, cancel, run }
}

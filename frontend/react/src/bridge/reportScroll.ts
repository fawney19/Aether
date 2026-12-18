import { watch, onBeforeUnmount } from 'vue'
import { useRoute, useRouter } from 'vue-router'

// The console scrolls a panel, so browser history cannot restore its position.
// Retain only the last report within this shell. A new visit via the sidebar
// must always start at the top.
export function useReportScroll(getPage: () => HTMLElement | undefined) {
  const route = useRoute()
  const router = useRouter()
  const dashboard = (path: string) => path === '/admin/dashboard' || path === '/dashboard'
  let saved: { route: string; top: number } | undefined
  let returning = false
  let cancel: (() => void) | undefined
  const unlisten = router.options.history.listen((to, _from, info) => {
    returning = info.delta < 0 && !!saved && router.resolve(to).fullPath === saved.route
  })
  const removeGuard = router.afterEach((to, from, failure) => {
    if (failure || from.path === to.path) {
      returning = false
      return
    }
    if (dashboard(from.path)) {
      const top = getPage()?.closest('.app-shell__content')?.scrollTop ?? 0
      saved = top ? { route: from.fullPath, top } : undefined
    }
  })
  watch(
    () => route.path,
    () => {
      cancel?.()
      const page = getPage()
      const panel = page?.closest<HTMLElement>('.app-shell__content')
      const top = returning && saved?.route === route.fullPath ? saved.top : 0
      returning = false
      if (!panel || !page) return
      panel.scrollTo(0, 0)
      if (!top) return
      // The day series may load after the summary. Stop on any user navigation.
      const controller = new AbortController()
      const observer = new ResizeObserver(() => {
        if (
          panel.scrollHeight - panel.clientHeight >= top ||
          page.querySelector('.report-period, [role="alert"]')
        ) {
          panel.scrollTop = top
          stop()
        }
      })
      const timer = window.setTimeout(() => stop(), 8000)
      function stop() {
        observer.disconnect()
        controller.abort()
        window.clearTimeout(timer)
        cancel = undefined
      }
      cancel = stop
      for (const event of ['wheel', 'touchstart', 'pointerdown', 'keydown']) {
        panel.addEventListener(event, stop, { signal: controller.signal, passive: true })
      }
      observer.observe(page)
    },
  )
  onBeforeUnmount(() => {
    unlisten()
    removeGuard()
    cancel?.()
  })
}

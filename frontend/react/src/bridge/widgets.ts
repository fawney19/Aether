import { createElement, useSyncExternalStore, type ComponentType, type ReactPortal } from 'react'
import { createPortal } from 'react-dom'
import { defineComponent, h, markRaw, onBeforeUnmount, onMounted, watch, ref, type PropType } from 'vue'

// Vue retains the async lifecycle and request state. The React tree owns all
// presentation, including context, keyboard handling, routing and toasts.
export function createWidgets() {
  const listeners = new Set<() => void>()
  const portals = new Map<HTMLElement, ReactPortal>()
  let snapshot: ReactPortal[] = []
  let sequence = 0
  const read = () => snapshot
  const subscribe = (fn: () => void) => {
    listeners.add(fn)
    return () => {
      listeners.delete(fn)
    }
  }
  function publish() {
    snapshot = Array.from(portals.values())
    for (const fn of listeners) fn()
  }
  function Widgets() {
    return useSyncExternalStore(subscribe, read)
  }
  function view<Props extends object>(Component: ComponentType<Props>) {
    return markRaw(
      defineComponent({
        name: 'ReactView',
        props: { model: { type: Object as PropType<Props>, required: true } },
        setup(props) {
          const target = ref<HTMLElement>()
          const id = String(++sequence)
          function update() {
            const node = target.value
            if (!node) return
            portals.set(node, createPortal(createElement(Component, props.model as Props), node, id))
            publish()
          }
          onMounted(update)
          // Track changes to cells as well as replacement of the page model.
          // Stop at row fields so large request payloads stay outside the watcher.
          watch(() => props.model, update, { deep: 3, flush: 'post' })
          onBeforeUnmount(() => {
            if (target.value && portals.delete(target.value)) publish()
          })
          return () => h('div', { class: 'react-view', ref: target })
        },
      }),
    )
  }
  return { Widgets, view }
}

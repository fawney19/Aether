import { useRef, type FocusEvent, type PointerEvent } from 'react'
import { useTiming } from '../ui/Timing'

// Keep hover local to the scroll container. Reading geometry on entry, rather
// than on pointermove, leaves scrolling and the React render loop independent.
export function useRailHover() {
  const { reduce } = useTiming()
  const ink = useRef<HTMLSpanElement>(null)
  function hide() {
    if (ink.current) ink.current.removeAttribute('data-visible')
  }
  function follow(e: PointerEvent<HTMLElement> | FocusEvent<HTMLElement>) {
    const mark = ink.current
    if (!mark || !(e.target instanceof Element)) return
    const link = e.target.closest('a')
    if (
      !link ||
      link.hasAttribute('aria-current') ||
      link.closest('[inert]') ||
      ('pointerType' in e ? e.pointerType !== 'mouse' : !link.matches(':focus-visible'))
    ) {
      hide()
      return
    }
    if (e.relatedTarget instanceof Node && link.contains(e.relatedTarget)) return
    const bounds = e.currentTarget.getBoundingClientRect()
    const item = link.getBoundingClientRect()
    const transform = 'translateY(' + (item.top - bounds.top + e.currentTarget.scrollTop) + 'px)'
    if (reduce || !mark.hasAttribute('data-visible')) {
      mark.style.transitionProperty = 'opacity'
      mark.style.transform = transform
      // The first hover starts at its own row, not at the top of the sidebar.
      void mark.offsetHeight
      mark.style.removeProperty('transition-property')
    } else {
      mark.style.transform = transform
    }
    mark.style.height = item.height + 'px'
    mark.dataset.visible = ''
  }
  return {
    ink,
    events: {
      onPointerOver: follow,
      onPointerLeave: hide,
      onFocusCapture: follow,
      onBlurCapture: hide,
      onPointerCancel: hide,
    },
  }
}

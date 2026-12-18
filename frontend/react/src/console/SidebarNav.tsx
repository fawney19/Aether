import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { ChevronDown } from 'lucide-react'
import { PlainButton } from '../ui/Controls'
import { NavItems, revealActiveLink } from './NavViews'
import { selectedPath, type Group } from './navigation'
import { readFolded, saveFolded } from './sidebarState'
import { useConsole } from './store'
import { useRailHover } from './useRailHover'
import { posters } from '../brand/posters'

export function SidebarNav({
  groups,
  compact = false,
  close,
}: {
  groups: Group[]
  compact?: boolean
  close?: () => void
}) {
  const { role, tr, info, options } = useConsole()
  const path = selectedPath(info)
  const currentGroup = groups.find(g => g.items.some(item => item.path === path))?.key
  const [folded, setFolded] = useState(() => readFolded(role).filter(name => name !== currentGroup))
  const list = useRef<HTMLElement>(null)
  const { ink, events } = useRailHover()
  const id = useId()
  const scope = close ? 'mobile' : 'rail'
  const activeFolded = !!currentGroup && folded.includes(currentGroup)
  useEffect(() => saveFolded(role, folded), [role, folded])
  useLayoutEffect(() => {
    if (currentGroup)
      setFolded(previous =>
        previous.includes(currentGroup) ? previous.filter(name => name !== currentGroup) : previous,
      )
  }, [info.path, currentGroup])
  useLayoutEffect(() => {
    ink.current?.removeAttribute('data-visible')
    revealActiveLink(list.current)
  }, [path, compact, options.density, activeFolded, ink])
  useEffect(() => {
    const menu = list.current
    if (!menu) return
    let lastHeight = menu.clientHeight
    const watcher = new ResizeObserver(() => {
      if (menu.clientHeight < lastHeight) revealActiveLink(menu)
      lastHeight = menu.clientHeight
    })
    watcher.observe(menu)
    return () => watcher.disconnect()
  }, [])
  function toggle(name: string) {
    setFolded(prev => (prev.includes(name) ? prev.filter(k => k !== name) : [...prev, name]))
  }
  const style = { '--sidebar-image': 'url("' + posters[options.theme] + '")' } as CSSProperties
  return (
    <nav
      className="rail-nav sidebar-nav"
      ref={list}
      {...events}
      id={id}
      data-scope={scope}
      aria-label={tr('主导航', 'Navigation')}
      style={style}
      onKeyDown={event => {
        if (!(event.target instanceof HTMLAnchorElement) || !['ArrowDown', 'ArrowUp'].includes(event.key))
          return
        const links = Array.from(event.currentTarget.querySelectorAll('a')).filter(a => !a.closest('[inert]'))
        const pos = links.indexOf(event.target)
        if (pos < 0) return
        event.preventDefault()
        links[(pos + (event.key === 'ArrowUp' ? -1 : 1) + links.length) % links.length]?.focus()
      }}
    >
      <span className="rail-hover" ref={ink} aria-hidden />
      {groups.map(g => {
        const open = compact || !folded.includes(g.key)
        const groupId = id + '-' + g.key
        return (
          <section
            key={g.key}
            data-expanded={open}
            data-current-group={currentGroup === g.key || undefined}
            aria-label={g.title}
          >
            {!compact && (
              <h2>
                <PlainButton
                  className="rail-heading-toggle"
                  aria-expanded={open}
                  aria-controls={groupId}
                  onPress={() => toggle(g.key)}
                >
                  {g.title}
                  <span aria-hidden />
                  <ChevronDown size={13} aria-hidden />
                </PlainButton>
              </h2>
            )}
            <div
              className="rail-items"
              id={groupId}
              inert={!open}
              onTransitionEnd={event => {
                if (open && g.key === currentGroup && event.propertyName === 'grid-template-rows') {
                  revealActiveLink(list.current)
                }
              }}
            >
              <div>
                <NavItems items={g.items} compact={compact} close={close} scope={scope} />
              </div>
            </div>
          </section>
        )
      })}
    </nav>
  )
}

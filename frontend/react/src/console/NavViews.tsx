import { useEffect, useRef, useState } from 'react'
import { motion } from 'motion/react'
import {
  ChartPie,
  Activity,
  Users,
  ChevronDown,
  ChevronUp,
  Boxes,
  Settings2,
  Wallet,
  Layers,
  UserRoundCog,
  Waypoints,
  LogOut,
  ChevronsUpDown,
} from 'lucide-react'
import { Flyout, Hint, NavLink, PlainButton, Segments } from '../ui/Controls'
import { useGlide } from '../ui/Motion'
import { useTiming } from '../ui/Timing'
import { selectedPath, type Group, type RouteItem } from './navigation'
import { useConsole } from './store'
import wordmark from '@/components/brand/aether-nav.svg'
import symbol from '../brand/aether.svg'

export function Brand({ compact = false }: { compact?: boolean }) {
  const { site, subtitle, tr } = useConsole()
  return (
    <NavLink className="site-brand" aria-label={tr('返回首页', 'Home')} href="/">
      {compact || !site || site === 'Aether' ? (
        <img src={compact ? symbol : wordmark} alt="Aether" />
      ) : (
        <strong>{site}</strong>
      )}
      {!compact && <span>{subtitle || 'AI Gateway'}</span>}
    </NavLink>
  )
}
function useIdentity() {
  const { username: name, caption } = useConsole()
  const words = name.trim().split(/\s+/)
  const initials =
    words.length > 1
      ? words
          .slice(0, 2)
          .map(word => Array.from(word)[0])
          .join('')
      : Array.from(words[0]).slice(0, 2).join('')
  return {
    name,
    initials: initials.toUpperCase(),
    caption,
  }
}
export function Account({ close, compact = false }: { close?: () => void; compact?: boolean }) {
  return (
    <footer className="rail-footer">
      <Profile inRail compact={compact} close={close} />
    </footer>
  )
}

export function Profile({
  inRail = false,
  compact = false,
  close,
}: { inRail?: boolean; compact?: boolean; close?: () => void } = {}) {
  const { tr, signOut, role, canAccessAdmin } = useConsole()
  const { name, initials, caption } = useIdentity()
  const [open, setOpen] = useState(false)
  const full = inRail && !compact
  const dismiss = () => {
    setOpen(false)
    close?.()
  }
  return (
    <Flyout
      className="profile-menu"
      triggerClass={inRail ? 'rail-account' : 'account-button'}
      placement={inRail ? 'top start' : 'bottom end'}
      label={tr('账户菜单', 'Account menu')}
      trigger={
        <>
          <span className="avatar">{initials}</span>
          {full && (
            <>
              <span className="who">
                <strong>{name}</strong>
                <small>{caption}</small>
              </span>
              <ChevronsUpDown size={15} />
            </>
          )}
        </>
      }
      open={open}
      onChange={setOpen}
    >
      {!full && (
        <div className="profile-title">
          <strong>{name}</strong>
          <span>{caption}</span>
        </div>
      )}
      {canAccessAdmin && (
        <NavLink href={role === 'admin' ? '/dashboard' : '/admin/dashboard'} onPress={dismiss}>
          <Layers size={16} />
          {role === 'admin' ? tr('个人控制台', 'Personal console') : tr('管理控制台', 'Admin console')}
        </NavLink>
      )}
      <NavLink href="/lab/gateway" onPress={dismiss}>
        <Waypoints size={16} />
        {tr('Agent 接入', 'Agent setup')}
      </NavLink>
      <NavLink href="/dashboard/settings" onPress={dismiss}>
        <UserRoundCog size={16} />
        {tr('个人设置', 'Settings')}
      </NavLink>
      <PlainButton
        className="sign-out"
        onPress={() => {
          dismiss()
          void signOut()
        }}
      >
        <LogOut size={16} />
        {tr('退出登录', 'Log out')}
      </PlainButton>
    </Flyout>
  )
}
const glyphs: Record<string, typeof ChartPie> = {
  Overview: ChartPie,
  Gateway: Waypoints,
  Operations: Activity,
  Customers: Users,
  Management: Boxes,
  System: Settings2,
  Resources: Layers,
  Account: Wallet,
}
function groupIcon(group: Group) {
  return glyphs[group.key] ?? Layers
}

type NavScope = 'rail' | 'mobile' | 'split' | 'flyout'
export function NavItems({
  items,
  scope,
  compact,
  close,
}: {
  items: RouteItem[]
  scope: NavScope
  compact?: boolean
  close?: () => void
}) {
  const { info, prefetch } = useConsole()
  const { reduce } = useTiming()
  const glide = useGlide()
  const currentPath = selectedPath(info)
  return items.map(it => {
    const current = currentPath === it.path
    const link = (
      <NavLink
        href={it.path}
        onFocus={() => prefetch(it.path)}
        onPointerDown={() => prefetch(it.path)}
        onPress={close}
        aria-current={current ? 'page' : undefined}
        aria-label={it.label}
        key={it.path}
      >
        {current && (
          <motion.span
            aria-hidden
            className="nav-mark"
            transition={glide}
            initial={false}
            layoutId={reduce || scope === 'flyout' ? undefined : scope + '-active'}
          />
        )}
        <it.icon size={scope === 'rail' || scope === 'mobile' ? 17 : 16} />
        <span className="rail-label">{it.label}</span>
      </NavLink>
    )
    return compact ? (
      <Hint key={it.path} text={it.label} placement="right">
        {link}
      </Hint>
    ) : (
      link
    )
  })
}

// Move only the menu. The page may already be scrolled to a table or a form.
export function revealActiveLink(container: HTMLElement | null) {
  const selected = container?.querySelector('a[aria-current=page]')
  if (!container || !selected || selected.closest('[inert]')) return
  const item = selected.getBoundingClientRect(),
    bounds = container.getBoundingClientRect()
  if (item.top < bounds.top) container.scrollTop += item.top - bounds.top - 10
  if (item.bottom > bounds.bottom) container.scrollTop += item.bottom - bounds.bottom + 10
}

export function NavigationLinks({
  groups,
  close,
  scope,
}: {
  groups: Group[]
  close?: () => void
  scope: 'split' | 'mobile' | 'flyout'
}) {
  const { info, tr } = useConsole()
  const nav = useRef<HTMLElement>(null)
  const currentPath = selectedPath(info)
  useEffect(() => {
    revealActiveLink(nav.current)
  }, [currentPath, scope, groups[0]?.key])
  return (
    <nav className="rail-nav" ref={nav} data-scope={scope} aria-label={tr('主导航', 'Navigation')}>
      {groups.map(g => (
        <section key={g.key}>
          {scope === 'mobile' && groups.length > 1 && <h2>{g.title}</h2>}
          <div>
            <NavItems items={g.items} scope={scope} close={close} />
          </div>
        </section>
      ))}
    </nav>
  )
}

export function SplitNav({ groups, close }: { groups: Group[]; close?: () => void }) {
  const { info, tr } = useConsole()
  const active = groups.find(g => g.items.some(i => i.path === selectedPath(info)))
  const [chosen, setChosen] = useState<string>()
  const visible = groups.find(g => g.key === chosen) ?? active ?? groups[0]
  const options = groups.map(g => {
    const Glyph = groupIcon(g)
    return {
      id: g.key,
      name: g.title,
      label: (
        <>
          <Glyph size={19} />
          <span>{g.title}</span>
          {active === g && active !== visible && <i />}
        </>
      ),
    }
  })
  return (
    <div className="split-nav">
      <div className="split-groups">
        {!close && <Brand compact />}
        <Segments
          label={tr('导航分组', 'Navigation groups')}
          value={visible.key}
          options={options}
          className="group-switch"
          onChange={setChosen}
          vertical={!close}
        />
        {!close && <Profile />}
      </div>
      <div className="split-items">
        {!close && (
          <div className="group-heading">
            <strong>{visible.title}</strong>
            <span>{String(visible.items.length).padStart(2, '0')}</span>
          </div>
        )}
        <NavigationLinks groups={[visible]} scope={close ? 'mobile' : 'split'} close={close} />
      </div>
    </div>
  )
}
export function GroupBar({ groups, dock = false }: { groups: Group[]; dock?: boolean }) {
  const { info, tr } = useConsole()
  const [open, setOpen] = useState('')
  useEffect(() => {
    setOpen('')
  }, [info.path])
  return (
    <nav
      className={dock ? 'group-bar dock-bar' : 'group-bar top-bar'}
      aria-label={tr('导航分组', 'Navigation groups')}
    >
      {groups.map(g => {
        const Glyph = groupIcon(g)
        const current = g.items.some(i => i.path === selectedPath(info))
        return (
          <Flyout
            nonModal
            key={g.key}
            label={g.title}
            triggerClass="group-trigger"
            className={'nav-flyout' + (g.items.length > 6 ? ' wide' : '')}
            current={current}
            trigger={
              <>
                <Glyph size={17} />
                <span>{g.title}</span>
                {dock ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
              </>
            }
            placement={dock ? 'top' : 'bottom start'}
            open={open === g.key}
            onChange={next => setOpen(previous => (next ? g.key : previous === g.key ? '' : previous))}
          >
            <NavigationLinks groups={[g]} scope="flyout" close={() => setOpen('')} />
          </Flyout>
        )
      })}
    </nav>
  )
}

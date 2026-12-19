import { lazy, Suspense, useEffect, useRef, useState, type CSSProperties } from 'react'
import { ChevronRight, Github, Menu, PanelLeftClose, PanelLeftOpen, X } from 'lucide-react'
import { Hint, NavLink, PlainButton } from '../ui/Controls'
import { Drawer } from '../ui/Feedback'
import { useMedia } from '../ui/Timing'
import { Brand, Account, Profile, NavigationLinks, SplitNav, GroupBar } from './NavViews'
import { SidebarNav } from './SidebarNav'
import { Appearance, LocaleToggle } from './Appearance'
import { PageTitle } from '../shared/Structure'
import { resolveSkin } from '../skins/registry'
import { useConsole } from './store'
const Studio = lazy(() => import('../features/Studio'))
function readLayout(key: string, fallback: string) {
  try {
    return localStorage.getItem(`aether.preview.${key}`) ?? fallback
  } catch {
    return fallback
  }
}
function persist(key: string, value: string) {
  try {
    localStorage.setItem(`aether.preview.${key}`, value)
  } catch {
    /* temporary mode */
  }
}
function MobileMenu() {
  const { tr, role, info, groups, options } = useConsole()
  const [open, setOpen] = useState(false)
  const close = () => setOpen(false)
  useEffect(close, [role, info.path])
  return (
    <>
      <PlainButton
        className="tools-icon mobile"
        aria-expanded={open}
        aria-label={tr('打开菜单', 'Menu')}
        onPress={() => setOpen(true)}
      >
        <Menu size={20} />
      </PlainButton>
      <Drawer.Backdrop isOpen={open} onOpenChange={setOpen} className="overlay" isDismissable>
        <Drawer.Content placement="left" className="sheet-container">
          <Drawer.Dialog
            className="mobile-nav"
            data-drawer-layout={options.layout}
            aria-label={tr('主导航', 'Menu')}
          >
            <div className="between">
              <strong>{tr('导航', 'Navigation')}</strong>
              <PlainButton className="tools-icon" aria-label={tr('关闭菜单', 'Close')} onPress={close}>
                <X size={19} />
              </PlainButton>
            </div>
            {options.layout === 'side' ? (
              <SidebarNav key={role} groups={groups} close={close} />
            ) : options.layout === 'split' ? (
              <SplitNav groups={groups} close={close} />
            ) : (
              <NavigationLinks groups={groups} close={close} scope="mobile" />
            )}
            <Account close={close} />
          </Drawer.Dialog>
        </Drawer.Content>
      </Drawer.Backdrop>
    </>
  )
}
const clampWidth = (n: number) => (Number.isFinite(n) ? Math.max(200, Math.min(480, n)) : 260)
export function Shell() {
  const { role, info, groups, trail, tr, options } = useConsole()
  const { layout } = options
  const dashboard = info.name === 'Dashboard' || info.name === 'AdminDashboard'
  const landscape = dashboard && resolveSkin(options.skin).dashboard === 'landscape'
  const mobile = useMedia('(max-width: 1023px)')
  const side = layout === 'side'
  const split = layout === 'split'
  const horizontal = layout === 'dock' || layout === 'top'
  const [collapsed, setCollapsed] = useState(() => readLayout('collapsed', 'false') === 'true')
  const [width, setWidth] = useState(() => clampWidth(Number(readLayout('width', '260'))))
  const [sizing, setSizing] = useState(false)
  const drag = useRef(0)
  const toggleLabel = collapsed ? tr('展开侧边栏', 'Expand sidebar') : tr('收起侧边栏', 'Collapse sidebar')
  useEffect(() => {
    persist('collapsed', String(collapsed))
    persist('width', String(width))
  }, [width, collapsed])
  const railWidth = side ? (collapsed ? 68 : width) : split ? 266 : 0
  return (
    <div
      className="console-shell"
      data-collapsed={side && collapsed}
      data-layout={layout}
      data-sizing={sizing}
      style={{ '--rail-width': `${railWidth}px` } as CSSProperties}
    >
      {!mobile && side && (
        <aside className="rail sidebar" data-compact={collapsed}>
          {!collapsed && (
            <div
              className="resize"
              role="separator"
              tabIndex={0}
              aria-orientation="vertical"
              aria-label={tr('调整导航栏宽度', 'Resize navigation sidebar')}
              aria-valuenow={width}
              aria-valuemin={200}
              aria-valuemax={480}
              onDoubleClick={() => setWidth(260)}
              onKeyDown={e => {
                if (['ArrowLeft', 'ArrowRight'].includes(e.key)) {
                  e.preventDefault()
                  setWidth(clampWidth(width + (e.key === 'ArrowRight' ? 10 : -10)))
                }
              }}
              onPointerDown={e => {
                if (e.button !== 0) return
                drag.current = width - e.clientX
                e.currentTarget.setPointerCapture(e.pointerId)
                setSizing(true)
              }}
              onPointerMove={e => {
                if (e.currentTarget.hasPointerCapture(e.pointerId))
                  setWidth(clampWidth(drag.current + e.clientX))
              }}
              onLostPointerCapture={() => setSizing(false)}
            />
          )}
          <div className="rail-heading">
            <Brand compact={collapsed} />
            <Hint text={toggleLabel} placement="right">
              <PlainButton
                className="tools-icon"
                aria-label={toggleLabel}
                aria-expanded={!collapsed}
                onPress={() => setCollapsed(!collapsed)}
              >
                {collapsed ? <PanelLeftOpen size={17} /> : <PanelLeftClose size={17} />}
              </PlainButton>
            </Hint>
          </div>
          <SidebarNav key={role} groups={groups} compact={collapsed} />
          <Account compact={collapsed} />
        </aside>
      )}
      {!mobile && split && (
        <aside className="rail divided">
          <SplitNav groups={groups} key={info.path} />
        </aside>
      )}
      <div className="shell-main app-shell__content">
        <div id="gateway-notice" />
        <header className="console-top">
          {(mobile || horizontal) && <Brand />}
          {!mobile && layout === 'top' && <GroupBar groups={groups} />}
          {!mobile && layout !== 'top' && (
            <div className="crumbs" aria-label={tr('当前位置', 'Breadcrumb')}>
              {trail.map((c, i) => (
                <span key={c.label}>
                  {i > 0 && <ChevronRight size={13} />}
                  {c.href ? <NavLink href={c.href}>{c.label}</NavLink> : c.label}
                </span>
              ))}
            </div>
          )}
          <div id="breadcrumb-actions" />
          <div className="tool-strip">
            {!mobile && horizontal && <Profile />}
            <div id="gateway-tools" />
            <LocaleToggle />
            <Appearance />
            <a
              className="tools-icon github"
              href="https://github.com/fawney19/Aether"
              target="_blank"
              rel="noopener noreferrer"
              aria-label="GitHub"
            >
              <Github size={17} />
            </a>
            {mobile && <MobileMenu />}
          </div>
          {mobile && layout === 'top' && <GroupBar groups={groups} />}
        </header>
        <main className="content" id="workspace" data-landscape={landscape || undefined}>
          {dashboard && !landscape && (
            <div className="screen react-view console-intro">
              <PageTitle
                hero
                scenes
                title={tr('仪表盘', 'Dashboard')}
                details={
                  role === 'admin'
                    ? tr('全站用量与服务表现', 'Gateway usage and performance')
                    : tr('我的用量与费用', 'My usage and spending')
                }
              />
            </div>
          )}
          {info.name.startsWith('lab-') && (
            <Suspense fallback={<div role="status">{tr('加载中…', 'Loading…')}</div>}>
              <Studio />
            </Suspense>
          )}
          <div id="gateway-page" />
        </main>
        {layout === 'dock' && <GroupBar groups={groups} dock />}
      </div>
    </div>
  )
}

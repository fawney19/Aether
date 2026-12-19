import { useLayoutEffect, useEffect, useState, useMemo, type ComponentType } from 'react'
import { createRoot } from 'react-dom/client'
import { flushSync } from 'react-dom'
import { I18nProvider, RouterProvider } from 'react-aria-components'
import { browserHref } from './links'
import { preferenceKey, restoreSettings, saveSettings, type Preferences } from '../domain/workspace'
import { registerCharts } from '../skins/charts'
import { resolveSkin } from '../skins/registry'
import { ConsoleContext, type Workspace } from '../console/store'
import { Shell } from '../console/Shell'
import { Timing } from '../ui/Timing'
import { Feedback } from '../ui/Feedback'
import '../styles/heroui.css'
import '../styles/tokens.css'
import '../styles/controls.css'
import '../styles/layout.css'
import '../styles/shell.css'
import '../styles/components.css'
import '../styles/navigation.css'
import '../styles/sidebar.css'
import '../styles/shared.css'
import '../styles/motion.css'

const useHref = (href: string) => browserHref(href, import.meta.env.BASE_URL)

function settings() {
  const value = restoreSettings()
  return { ...value, skin: resolveSkin(value.skin).id }
}

function WorkspaceApp({ data, Widgets }: { data: Workspace; Widgets: ComponentType }) {
  const [options, setOptions] = useState(settings)
  useLayoutEffect(() => {
    data.setDashboardLayout(resolveSkin(options.skin).dashboard)
  }, [data.setDashboardLayout, options.skin])
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === preferenceKey || event.key === null) {
        const value = settings()
        setOptions(value)
        data.setThemeMode(value.mode)
      }
    }
    window.addEventListener('storage', sync)
    return () => window.removeEventListener('storage', sync)
  }, [data.setThemeMode])
  const change = (next: Preferences) => {
    setOptions(next)
    saveSettings(next)
    data.setThemeMode(next.mode)
  }
  const current = useMemo(() => ({ ...options, mode: data.mode }), [options, data.mode])
  const tr = (zh: string, en: string) => (data.lang === 'zh' ? zh : en)
  return (
    <I18nProvider locale={tr('zh-CN', 'en-US')}>
      <RouterProvider navigate={data.navigate} useHref={useHref}>
        <Timing options={current}>
          <Feedback>
            <ConsoleContext.Provider value={{ ...data, options: current, change, tr }}>
              <Shell />
              <Widgets />
            </ConsoleContext.Provider>
          </Feedback>
        </Timing>
      </RouterProvider>
    </I18nProvider>
  )
}

export function mountConsole(element: HTMLElement, initial: Workspace, Widgets: ComponentType) {
  const html = document.documentElement
  const scopedKeys = [
    'console',
    'skin',
    'theme',
    'tone',
    'reduced',
    'reduceMotion',
    'marker',
    'header',
    'density',
    'tempo',
  ]
  const previous = scopedKeys.map(key => [key, html.dataset[key]] as const)
  const durations = ['press', 'select', 'panel', 'scene'].map(
    key => [`--t-${key}`, html.style.getPropertyValue(`--t-${key}`)] as const,
  )
  const removeCharts = registerCharts()
  const root = createRoot(element)
  html.dataset.console = 'react'
  const update = (data: Workspace) => root.render(<WorkspaceApp data={data} Widgets={Widgets} />)
  function dispose() {
    removeCharts()
    root.unmount()
    document.getElementById('aether-skin')?.remove()
    for (const [key, value] of previous)
      if (value === undefined) delete html.dataset[key]
      else html.dataset[key] = value
    for (const [key, value] of durations) html.style.setProperty(key, value)
  }
  function outlet(id: string) {
    const target = element.querySelector<HTMLElement>(`#${id}`)
    if (!target) throw new Error(`Missing console outlet #${id}`)
    return target
  }
  try {
    flushSync(() => update(initial))
    return {
      outlets: {
        page: outlet('gateway-page'),
        tools: outlet('gateway-tools'),
        notice: outlet('gateway-notice'),
      },
      update,
      dispose,
    }
  } catch (error) {
    dispose()
    throw error
  }
}

import { createContext, useContext } from 'react'
import type { Skin } from '../skins/types'
import type { Preferences } from '../domain/workspace'
import type { Group, Role, Lang, LocationInfo } from './navigation'

export interface Workspace {
  site: string
  subtitle: string
  username: string
  caption: string
  role: Role
  canAccessAdmin: boolean
  canOperateAdmin: boolean
  lang: Lang
  setLang: (lang: Lang) => void
  mode: Preferences['mode']
  setThemeMode: (mode: Preferences['mode']) => void
  setDashboardLayout: (layout: Skin['dashboard']) => void
  info: LocationInfo
  groups: Group[]
  trail: { label: string; href?: string }[]
  navigate: (path: string) => void
  prefetch: (path: string) => void
  signOut: () => Promise<void>
}
type AppModel = Workspace & {
  options: Preferences
  change: (options: Preferences) => void
  tr: (zh: string, en: string) => string
}
export const ConsoleContext = createContext<AppModel | null>(null)
export function useConsole() {
  const value = useContext(ConsoleContext)
  if (!value) throw Error('ConsoleContext required')
  return value
}

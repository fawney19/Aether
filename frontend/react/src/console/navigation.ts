import {
  LayoutDashboard,
  ChartNoAxesCombined,
  Activity,
  Key,
  KeyRound,
  Users,
  Wallet,
  Layers,
  Cog,
  Cpu,
  Gauge,
  Box,
  Megaphone,
  FolderTree,
  Database,
  Gift,
  Plug,
  Puzzle,
  CircleDollarSign,
  UserRoundSearch,
  BarChart3,
  SquareTerminal,
  Zap,
  Package,
  Shield,
  CreditCard,
  Server,
  Send,
  FileUp,
  Mail,
  ClipboardList,
  BellRing,
  type LucideIcon,
} from 'lucide-react'
import { safeInternalNavigationPath } from '../../../src/utils/navigationSecurity.ts'

export type Role = 'user' | 'admin'
export type Lang = 'zh' | 'en'
export interface LocationInfo {
  path: string
  name: string
  title: string
  fullPath: string
}
export interface RouteItem {
  path: string
  label: string
  icon: LucideIcon
}
export interface Group {
  key: string
  title: string
  items: RouteItem[]
}
export interface Menu {
  title?: string
  items: { name: string; href: string }[]
}

const icons: Record<string, LucideIcon> = {
  dashboard: LayoutDashboard,
  operations: Gauge,
  'user-stats': UserRoundSearch,
  'cost-analysis': CircleDollarSign,
  daily: ChartNoAxesCombined,
  'health-monitor': Activity,
  'endpoint-status': Activity,
  users: Users,
  providers: FolderTree,
  models: Layers,
  pool: Database,
  keys: Key,
  'api-keys': Key,
  wallets: Wallet,
  wallet: Wallet,
  billing: Package,
  'billing-plans': Package,
  'async-tasks': Zap,
  usage: BarChart3,
  announcements: Megaphone,
  'cache-monitoring': Gauge,
  modules: Puzzle,
  'provider-plugins': Plug,
  system: Cog,
  referrals: Gift,
  referral: Gift,
  'proxy-nodes': Server,
  'management-tokens': KeyRound,
  'payment-gateways': CreditCard,
  'gemini-files': FileUp,
  'server-chan': Send,
  bark: Send,
  'notification-service': BellRing,
  vscodex: SquareTerminal,
  email: Mail,
  'audit-logs': ClipboardList,
  'ip-security': Shield,
  'model-directives': Cpu,
}
export function adaptNavigation(groups: Menu[], admin: boolean): Group[] {
  const keys = admin ? ['Overview', 'Management', 'System'] : ['Overview', 'Resources', 'Account']
  const visited = new Set<string>()
  return groups.map((group, i) => ({
    key: keys[i] ?? String(i),
    title: group.title ?? '',
    items: group.items.flatMap(item => {
      const path = safeInternalNavigationPath(item.href)
      if (!path || visited.has(path) || (!admin && !/^\/dashboard(?:\/|[?#]|$)/.test(path))) return []
      visited.add(path)
      const key = path.split('/').at(-1) ?? ''
      return [{ path, label: item.name, icon: path === '/dashboard/models' ? Box : (icons[key] ?? Puzzle) }]
    }),
  }))
}
// Partition only the routes already allowed by the original role and module guards.
// Preserve the server order for extensions that don't have a built-in placement.
const adminSections = [
  ['Overview', '概览与分析', 'Insights', ['dashboard', 'daily', 'user-stats', 'cost-analysis']],
  [
    'Gateway',
    '网关接入',
    'Gateway',
    ['providers', 'models', 'pool', 'provider-plugins', 'proxy-nodes', 'model-directives'],
  ],
  [
    'Operations',
    '运行监控',
    'Operations',
    ['operations', 'health-monitor', 'usage', 'async-tasks', 'cache-monitoring'],
  ],
  [
    'Customers',
    '用户与计费',
    'Billing & users',
    ['users', 'keys', 'wallets', 'billing-plans', 'payment-gateways', 'referrals'],
  ],
  ['System', '系统', 'System', ['announcements', 'modules', 'system']],
] as const

export function workspaceNavigation(menus: Menu[], admin: boolean, lang: Lang): Group[] {
  const groups = adaptNavigation(menus, admin)
  if (!admin) {
    // Keep records next to the overview and insights. Optional module links are
    // still supplied by the role-aware Vue navigation, including their order.
    const records = groups.flatMap(group => group.items).find(item => item.path === '/dashboard/usage')
    const overview = groups.find(group => group.key === 'Overview')
    if (records && overview) {
      for (const group of groups) group.items = group.items.filter(item => item !== records)
      const dashboard = overview.items.findIndex(item => item.path === '/dashboard')
      overview.items.splice(dashboard + 1, 0, { ...records, label: lang === 'zh' ? '使用记录' : 'Requests' })
    }
    return groups.filter(group => group.items.length)
  }
  const remaining = new Map(groups.flatMap(group => group.items.map(item => [item.path, item] as const)))
  const sections: Group[] = adminSections.map(([key, zh, en, names]) => ({
    key,
    title: lang === 'zh' ? zh : en,
    items: names.flatMap(name => {
      const path = `/admin/${name}`
      const item = remaining.get(path)
      remaining.delete(path)
      return item ? [item] : []
    }),
  }))
  for (const group of groups) {
    const target =
      sections.find(s => s.key === (group.key === 'Management' ? 'Gateway' : group.key)) ?? sections[4]
    const extra = group.items.filter(item => remaining.has(item.path))
    const index = target.items.findIndex(item => item.path === '/admin/modules')
    target.items.splice(index === -1 ? target.items.length : index, 0, ...extra)
  }
  return sections.filter(s => s.items.length)
}

export function selectedPath(info: LocationInfo) {
  return info.name === 'UserAnalysisDetail' ? '/admin/user-stats' : info.path
}

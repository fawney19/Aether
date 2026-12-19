import { describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'
import { routes } from '../index'

vi.mock('../helpers', () => ({ view: () => ({ render: () => null }) }))

// Public URLs and named routes published in main 74b7668a4. Keep this
// independent of the current definitions so a removed entry fails CI.
const consoleRoutes = [
  ['/admin/dashboard', 'AdminDashboard'],
  ['/admin/operations', 'AdminOperationsDashboard'],
  ['/admin/users', 'Users'],
  ['/admin/keys', 'ApiKeys'],
  ['/admin/wallets', 'WalletsManagement'],
  ['/admin/payment-gateways', 'PaymentGatewaySettings'],
  ['/admin/billing-plans', 'BillingPlansManagement'],
  ['/admin/referrals', 'ReferralManagement'],
  ['/admin/management-tokens', 'AdminManagementTokens'],
  ['/admin/providers', 'ProviderManagement'],
  ['/admin/pool', 'PoolManagement'],
  ['/admin/models', 'ModelManagement'],
  ['/admin/routing', 'RoutingProfiles'],
  ['/admin/routing/new', 'RoutingProfileCreate'],
  ['/admin/routing/test-group', 'RoutingProfileDetail'],
  ['/admin/health-monitor', 'HealthMonitor'],
  ['/admin/usage', 'Usage'],
  ['/admin/user-stats', 'UserStats'],
  ['/admin/cost-analysis', 'CostAnalysis'],
  ['/admin/user-stats/test-user', 'UserAnalysisDetail'],
  ['/admin/performance-analysis', 'PerformanceAnalysis'],
  ['/admin/system', 'SystemSettings'],
  ['/admin/modules', 'ModuleManagement'],
  ['/admin/model-directives', 'ModelDirectivesManagement'],
  ['/admin/modules/chat-pii-redaction', 'ChatPiiRedactionModule'],
  ['/admin/modules/s3-backup', 'S3BackupSettings'],
  ['/admin/notification-service', 'ImportantNotificationModule'],
  ['/admin/modules/server-chan', 'ServerChanSettings'],
  ['/admin/modules/bark', 'BarkSettings'],
  ['/admin/email', 'EmailSettings'],
  ['/admin/ldap', 'LdapSettings'],
  ['/admin/oauth', 'OAuthSettings'],
  ['/admin/audit-logs', 'AuditLogs'],
  ['/admin/cache-monitoring', 'CacheMonitoring'],
  ['/admin/ip-security', 'IPSecurity'],
  ['/admin/announcements', 'AnnouncementManagement'],
  ['/admin/async-tasks', 'AsyncTasks'],
  ['/admin/proxy-nodes', 'ProxyNodes'],
  ['/admin/gemini-files', 'GeminiFilesManagement'],
  ['/dashboard', 'Dashboard'],
  ['/dashboard/api-keys', 'MyApiKeys'],
  ['/dashboard/management-tokens', 'ManagementTokens'],
  ['/dashboard/announcements', 'Announcements'],
  ['/dashboard/usage', 'MyUsage'],
  ['/dashboard/endpoint-status', 'EndpointStatus'],
  ['/dashboard/settings', 'Settings'],
  ['/dashboard/wallet', 'WalletCenter'],
  ['/dashboard/billing', 'BillingPlans'],
  ['/dashboard/referral', 'ReferralCenter'],
  ['/dashboard/models', 'ModelCatalog'],
  ['/dashboard/vscodex', 'VscodeControl'],
  ['/dashboard/async-tasks', 'UserAsyncTasks'],
] as const

describe('console compatibility with main', () => {
  it.each(consoleRoutes)('keeps %s under the same role boundary', (path, name) => {
    const router = createRouter({ history: createMemoryHistory(), routes })
    const resolved = router.resolve(path)
    expect(resolved.name).toBe(name)
    expect(resolved.meta.requiresAuth).toBe(true)
    expect(!!resolved.meta.requiresAdmin).toBe(path.startsWith('/admin/'))
  })

  it.each([
    ['/admin', '/admin/dashboard'],
    ['/admin/modules/important-notification', '/admin/notification-service'],
    ['/admin/server-chan', '/admin/modules/server-chan'],
    ['/admin/bark', '/admin/modules/bark'],
    ['/admin/video-tasks', '/admin/async-tasks'],
    ['/dashboard/async-tasks', '/dashboard/async-tasks'],
  ])('opens %s without dropping query or fragment', async (path, destination) => {
    const router = createRouter({ history: createMemoryHistory(), routes })
    await router.push(`${path}?source=bookmark#result`)
    expect(router.currentRoute.value.fullPath).toBe(`${destination}?source=bookmark#result`)
  })
})

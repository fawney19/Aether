import type { RouteRecordRaw } from 'vue-router'
import { view } from './helpers'

export const adminRoutes: RouteRecordRaw[] = [
  {
    path: '/admin',
    component: view(() => import('@/layouts/MainLayout.vue')),
    meta: { requiresAuth: true, requiresAdmin: true },
    children: [
      { path: '', redirect: '/admin/dashboard' },
      {
        path: 'dashboard',
        name: 'AdminDashboard',
        component: view(() => import('@/features/dashboard/pages/Dashboard.vue'))
      },
      {
        path: 'operations',
        name: 'AdminOperationsDashboard',
        component: view(() => import('@/features/dashboard/pages/AdminOperationsDashboard.vue'))
      },
      {
        path: 'users',
        name: 'Users',
        component: view(() => import('@/features/users/pages/Users.vue'))
      },
      {
        path: 'keys',
        name: 'ApiKeys',
        component: view(() => import('@/features/api-keys/pages/ApiKeys.vue'))
      },
      {
        path: 'wallets',
        name: 'WalletsManagement',
        component: view(() => import('@/features/wallet/pages/WalletsManagement.vue'))
      },
      {
        path: 'payment-gateways',
        name: 'PaymentGatewaySettings',
        component: view(() => import('@/features/wallet/pages/PaymentGatewaySettings.vue'))
      },
      {
        path: 'billing-plans',
        name: 'BillingPlansManagement',
        component: view(() => import('@/features/billing/pages/BillingPlansManagement.vue'))
      },
      {
        path: 'referrals',
        name: 'ReferralManagement',
        component: view(() => import('@/features/referrals/pages/ReferralManagement.vue'))
      },
      {
        path: 'management-tokens',
        name: 'AdminManagementTokens',
        component: view(() => import('@/features/api-keys/pages/ManagementTokens.vue')),
        meta: { module: 'management_tokens' }
      },
      {
        path: 'providers',
        name: 'ProviderManagement',
        component: view(() => import('@/features/providers/pages/ProviderManagement.vue'))
      },
      {
        path: 'pool',
        name: 'PoolManagement',
        component: view(() => import('@/features/pool/pages/PoolManagement.vue'))
      },
      {
        path: 'models',
        name: 'ModelManagement',
        component: view(() => import('@/features/models/pages/ModelManagement.vue'))
      },
      {
        path: 'routing',
        name: 'RoutingProfiles',
        redirect: to => ({
          name: 'ProviderManagement',
          query: { ...to.query, view: undefined, group: undefined },
          hash: to.hash,
        })
      },
      {
        path: 'routing/new',
        name: 'RoutingProfileCreate',
        redirect: to => ({
          name: 'ProviderManagement',
          query: { ...to.query, view: undefined, group: 'new' },
          hash: to.hash,
        })
      },
      {
        path: 'routing/:groupId',
        name: 'RoutingProfileDetail',
        redirect: to => ({
          name: 'ProviderManagement',
          query: { ...to.query, view: undefined, group: String(to.params.groupId) },
          hash: to.hash,
        })
      },
      {
        path: 'health-monitor',
        name: 'HealthMonitor',
        component: view(() => import('@/features/health-monitor/pages/HealthMonitor.vue'))
      },
      {
        path: 'usage',
        name: 'Usage',
        component: view(() => import('@/features/usage/pages/Usage.vue'))
      },
      {
        path: 'user-stats',
        name: 'UserStats',
        component: view(() => import('@/features/analytics/pages/UserStats.vue'))
      },
      {
        path: 'daily',
        name: 'AdminDailyReport',
        component: view(() => import('@/features/analytics/pages/ReportCenter.vue')),
        props: { admin: true }
      },
      {
        path: 'cost-analysis',
        name: 'CostAnalysis',
        component: view(() => import('@/features/analytics/pages/CostAnalysis.vue'))
      },
      {
        path: 'user-stats/:userId',
        name: 'UserAnalysisDetail',
        component: view(() => import('@/features/analytics/pages/UserAnalysisDetail.vue'))
      },
      {
        path: 'performance-analysis',
        name: 'PerformanceAnalysis',
        redirect: to => ({ path: '/admin/operations', query: { ...to.query, view: undefined } })
      },
      {
        path: 'system',
        name: 'SystemSettings',
        component: view(() => import('@/features/system-settings/pages/SystemSettings.vue'))
      },
      {
        path: 'provider-plugins',
        name: 'ProviderPluginCenter',
        component: view(() => import('@/features/providers/pages/ProviderPluginManager.vue'))
      },
      {
        path: 'modules',
        name: 'ModuleManagement',
        component: view(() => import('@/features/system-settings/pages/ModuleManagement.vue'))
      },
      {
        path: 'model-directives',
        name: 'ModelDirectivesManagement',
        component: view(() => import('@/features/model-directives/pages/ModelDirectivesManagement.vue')),
        meta: { module: 'model_directives' }
      },
      {
        path: 'modules/chat-pii-redaction',
        name: 'ChatPiiRedactionModule',
        component: view(() => import('@/features/system-settings/pages/ChatPiiRedaction.vue')),
        meta: { module: 'chat_pii_redaction' }
      },
      {
        path: 'modules/s3-backup',
        name: 'S3BackupSettings',
        component: view(() => import('@/features/system-settings/pages/S3BackupSettings.vue')),
        meta: { module: 's3_backup' }
      },
      {
        path: 'modules/important-notification',
        redirect: '/admin/notification-service'
      },
      {
        path: 'notification-service',
        name: 'ImportantNotificationModule',
        component: view(() => import('@/features/system-settings/pages/ImportantNotification.vue')),
        meta: { module: 'important_notification' }
      },
      {
        path: 'server-chan',
        redirect: '/admin/modules/server-chan'
      },
      {
        path: 'modules/server-chan',
        name: 'ServerChanSettings',
        component: view(() => import('@/features/system-settings/pages/ServerChanSettings.vue')),
        meta: { module: 'server_chan_push' }
      },
      {
        path: 'bark',
        redirect: '/admin/modules/bark'
      },
      {
        path: 'modules/bark',
        name: 'BarkSettings',
        component: view(() => import('@/features/system-settings/pages/BarkSettings.vue')),
        meta: { module: 'bark_push' }
      },
      {
        path: 'email',
        name: 'EmailSettings',
        component: view(() => import('@/features/system-settings/pages/EmailSettings.vue'))
      },
      {
        path: 'ldap',
        name: 'LdapSettings',
        component: view(() => import('@/features/system-settings/pages/LdapSettings.vue')),
        meta: { module: 'ldap' }
      },
      {
        path: 'oauth',
        name: 'OAuthSettings',
        component: view(() => import('@/features/system-settings/pages/OAuthSettings.vue')),
        meta: { module: 'oauth' }
      },
      {
        path: 'audit-logs',
        name: 'AuditLogs',
        component: view(() => import('@/features/audit/pages/AuditLogs.vue'))
      },
      {
        path: 'cache-monitoring',
        name: 'CacheMonitoring',
        component: view(() => import('@/features/cache/pages/CacheMonitoring.vue'))
      },
      {
        path: 'ip-security',
        name: 'IPSecurity',
        component: view(() => import('@/features/system-settings/pages/IPSecurity.vue'))
      },
      {
        path: 'announcements',
        name: 'AnnouncementManagement',
        component: view(() => import('@/features/announcements/pages/Announcements.vue'))
      },
      {
        path: 'async-tasks',
        name: 'AsyncTasks',
        component: view(() => import('@/features/tasks/pages/AsyncTasks.vue'))
      },
      {
        path: 'proxy-nodes',
        name: 'ProxyNodes',
        component: view(() => import('@/features/proxy-nodes/pages/ProxyNodes.vue')),
        meta: { module: 'proxy_nodes' }
      },
      {
        path: 'gemini-files',
        name: 'GeminiFilesManagement',
        component: view(() => import('@/features/files/pages/GeminiFilesManagement.vue'))
      },
      {
        path: 'video-tasks',
        redirect: '/admin/async-tasks'
      }
    ]
  }
]

import type { RouteRecordRaw } from 'vue-router'
import { view } from './helpers'

export const dashboardRoutes: RouteRecordRaw[] = [
  {
    path: '/dashboard',
    component: view(() => import('@/layouts/MainLayout.vue')),
    meta: { requiresAuth: true },
    children: [
      {
        path: '',
        name: 'Dashboard',
        component: view(() => import('@/features/dashboard/pages/Dashboard.vue'))
      },
      {
        path: 'api-keys',
        name: 'MyApiKeys',
        component: view(() => import('@/features/api-keys/pages/MyApiKeys.vue'))
      },
      {
        path: 'management-tokens',
        name: 'ManagementTokens',
        component: view(() => import('@/features/api-keys/pages/ManagementTokens.vue')),
        meta: { module: 'management_tokens' }
      },
      {
        path: 'announcements',
        name: 'Announcements',
        component: view(() => import('@/features/announcements/pages/Announcements.vue'))
      },
      {
        path: 'daily',
        name: 'MyDailyReport',
        component: view(() => import('@/features/analytics/pages/ReportCenter.vue')),
        props: { admin: false }
      },
      {
        path: 'usage',
        name: 'MyUsage',
        component: view(() => import('@/features/usage/pages/Usage.vue'))
      },
      {
        path: 'endpoint-status',
        name: 'EndpointStatus',
        component: view(() => import('@/features/health-monitor/pages/HealthMonitor.vue'))
      },
      {
        path: 'settings',
        name: 'Settings',
        component: view(() => import('@/features/users/pages/Settings.vue'))
      },
      {
        path: 'wallet',
        name: 'WalletCenter',
        component: view(() => import('@/features/wallet/pages/WalletCenter.vue'))
      },
      {
        path: 'billing',
        name: 'BillingPlans',
        component: view(() => import('@/features/billing/pages/BillingPlans.vue'))
      },
      {
        path: 'referral',
        name: 'ReferralCenter',
        component: view(() => import('@/features/referrals/pages/ReferralCenter.vue')),
        meta: { module: 'referral' }
      },
      {
        path: 'models',
        name: 'ModelCatalog',
        component: view(() => import('@/features/models/pages/ModelCatalog.vue'))
      },
      {
        path: 'vscodex',
        name: 'VscodeControl',
        component: view(() => import('@/features/vscode/pages/VscodeControl.vue'))
      },
      {
        path: 'async-tasks',
        name: 'UserAsyncTasks',
        component: view(() => import('@/features/tasks/pages/MyTasks.vue'))
      }
    ]
  }
]

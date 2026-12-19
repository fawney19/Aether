import type { RouteRecordRaw } from 'vue-router'
import { view } from './helpers'

const guide = view(() => import('@/views/public/guide/Guide.vue'))

export const publicRoutes: RouteRecordRaw[] = [
  {
    path: '/status',
    name: 'PublicStatus',
    component: view(() => import('@/views/public/Status.vue')),
    meta: { requiresAuth: false }
  },
  {
    path: '/',
    name: 'Home',
    component: view(() => import('@/views/public/Home.vue')),
    meta: { requiresAuth: false }
  },
  {
    path: '/register',
    name: 'RegisterEntry',
    component: view(() => import('@/views/public/Home.vue')),
    meta: { requiresAuth: false }
  },
  {
    path: '/privacy-policy',
    name: 'PrivacyPolicy',
    component: view(() => import('@/views/public/PrivacyPolicy.vue')),
    meta: { requiresAuth: false }
  },
  {
    path: '/guide',
    children: [
      { path: '', name: 'GuideOverview', component: guide, meta: { guide: 'overview', requiresAuth: false } },
      { path: 'architecture', name: 'GuideArchitecture', component: guide, meta: { guide: 'architecture', requiresAuth: false } },
      { path: 'concepts', name: 'GuideConcepts', component: guide, meta: { guide: 'concepts', requiresAuth: false } },
      { path: 'strategy', name: 'GuideStrategy', component: guide, meta: { guide: 'strategy', requiresAuth: false } },
      { path: 'advanced', name: 'GuideAdvanced', component: guide, meta: { guide: 'advanced', requiresAuth: false } },
      { path: 'modules', name: 'GuideModules', component: guide, meta: { guide: 'modules', requiresAuth: false } },
      { path: 'faq', name: 'GuideFaq', component: guide, meta: { guide: 'faq', requiresAuth: false } },
    ],
    meta: { requiresAuth: false }
  },
  {
    path: '/guide/:pathMatch(.*)*',
    redirect: { path: '/', query: {}, hash: '' }
  },
  {
    path: '/auth/callback',
    name: 'AuthCallback',
    component: view(() => import('@/views/public/AuthCallback.vue')),
    meta: { requiresAuth: false }
  }
]

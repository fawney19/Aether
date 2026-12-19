import { describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'
import { chapters, guideApiBase, guidePath } from '@/views/public/guide/content'
import { publicRoutes } from '../public'
import { routes } from '../index'

vi.mock('../helpers', () => ({ view: () => ({ render: () => null }) }))

describe('public bookmarks from main', () => {
  it.each([
    ['/', 'Home'], ['/status', 'PublicStatus'], ['/register', 'RegisterEntry'],
    ['/privacy-policy', 'PrivacyPolicy'], ['/auth/callback', 'AuthCallback'],
    ['/guide', 'GuideOverview'], ['/guide/', 'GuideOverview'],
    ['/guide/architecture?tab=examples#routing', 'GuideArchitecture'],
    ['/guide/concepts#priority-management', 'GuideConcepts'], ['/guide/strategy', 'GuideStrategy'],
    ['/guide/advanced', 'GuideAdvanced'], ['/guide/modules', 'GuideModules'], ['/guide/faq', 'GuideFaq'],
  ])('preserves %s without authentication', async (path, name) => {
    const router = createRouter({ history: createMemoryHistory(), routes: publicRoutes })
    await router.push(path)
    const current = router.currentRoute.value
    expect(current.name).toBe(name)
    expect(current.fullPath).toBe(path)
    expect(current.matched.every(record => record.meta.requiresAuth === false)).toBe(true)
  })

  it.each([
    ['overview', ['production', 'config-steps', 'reverse-proxy', 'async-tasks', 'proxy-config']],
    ['concepts', ['create-model', 'add-provider', 'add-endpoint', 'add-key', 'model-permission', 'link-model', 'model-mapping', 'reverse-proxy', 'priority-management']],
    ['strategy', ['request-logging', 'scheduling', 'rate-limit', 'payload-cleanup', 'cron-tasks']],
    ['advanced', ['format-conversion', 'stream-policy', 'header-body-edit', 'model-mapping', 'regex-mapping', 'balance-monitor', 'config-export', 'lock-key']],
    ['modules', ['management-tokens', 'email-config', 'oauth-login', 'ldap-auth']],
  ] as const)('keeps the original %s chapter links', (chapter, anchors) => {
    const sections = chapters.find(item => item.id === chapter)?.sections
    expect(sections?.map(item => item.id)).toEqual(expect.arrayContaining([...anchors]))
  })

  it.each([
    ['https://example.org/', 'https://example.org/v1'],
    ['http://127.0.0.1:8084/v1/', 'http://127.0.0.1:8084/v1'],
    ['https://example.org/proxy/aether', 'https://example.org/proxy/aether/v1'],
    ['file:///example', ''], ['example.org', ''], ['https://user@example.org', ''],
    ['https://example.org/?query=true', ''],
  ])('formats the gateway address in guide examples for %s', (input, expected) => {
    expect(guideApiBase(input)).toBe(expected)
  })

  it('keeps linked sections unique and points to real console pages', () => {
    const router = createRouter({ history: createMemoryHistory(), routes })
    for (const chapter of chapters) {
      expect(router.resolve(guidePath(chapter)).meta.guide).toBe(chapter.id)
      expect(new Set(chapter.sections.map(section => section.id)).size).toBe(chapter.sections.length)
      for (const section of chapter.sections) {
        expect([...section.title, ...section.body].every(text => text.trim().length > 0)).toBe(true)
        if (section.link) expect(router.resolve(section.link).matched.length).toBeGreaterThan(0)
      }
    }
  })

  it('sends unknown legacy guide addresses home without query parameters', async () => {
    const router = createRouter({ history: createMemoryHistory(), routes: publicRoutes })
    await router.push('/guide/missing?tab=examples#routing')
    expect(router.currentRoute.value.fullPath).toBe('/')
  })
})

import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { openBrowser } from './browser.mjs'
import { consoleRoutes } from '../../src/router/routes/__tests__/mainRoutes.ts'
import { labPages } from '../src/console/lab.ts'

// Only the disposable gateway created by tools/verify_console_ui.py is in scope.
const { base, admin, personal, userId, groupId } = JSON.parse(readFileSync(0, 'utf8'))
const { browser, page, errors } = await openBrowser(base, [
  // No refresh cookie before login or after logout. The empty database has
  // neither a published status page nor a custom module order.
  '401 POST /api/auth/refresh',
  '404 GET /api/public/health/v2/objects',
  '404 GET /api/admin/system/configs/module_management.extension_order',
])

async function open(path) {
  const response = await page.goto(path, { waitUntil: 'domcontentloaded' })
  assert.equal(response?.status(), 200, path)
}
async function workspace(path) {
  await page.waitForURL(url => url.pathname === path)
  await page.locator('html[data-console="react"] #workspace').waitFor()
  const target = path.startsWith('/lab/') ? '#workspace .studio' : '#gateway-page'
  await page.waitForFunction(
    selector => document.querySelector(selector)?.innerText.trim().length > 2,
    target,
  )
}
async function login(account) {
  await page.locator('button.account').click()
  await page.locator('input[autocomplete="username"]').fill(account.username)
  await page.locator('input[autocomplete="current-password"]').fill(account.password)
  await page.locator('form:has(#username) button[type="submit"]').click()
}
async function profile() {
  await page.locator('button[aria-label="账户菜单"], button[aria-label="Account menu"]').first().click()
}
async function logout() {
  await profile()
  await page.locator('button.sign-out').click()
  await page.locator('button.account').waitFor()
  assert.equal(await page.locator('html[data-console="react"]').count(), 0)
}

async function checkAnnouncements() {
  await open('/admin/announcements')
  await workspace('/admin/announcements')
  await page
    .getByTitle(/^(新建公告|New announcement)$/)
    .first()
    .click()
  await page.locator('#title').fill('Console fixture')
  await page.locator('#content').fill('Visible only inside the isolated test gateway.')
  await page.getByRole('button', { name: /^(创建|Create)$/ }).click()
  const rows = page.locator('#gateway-page tbody tr')
  const created = rows.filter({ hasText: 'Console fixture' })
  await created.getByRole('button', { name: /^(编辑公告|Edit announcement)$/ }).click()
  await page.locator('#title').fill('Updated fixture')
  await page.getByRole('button', { name: /^(保存|Save)$/ }).click()
  const updated = rows.filter({ hasText: 'Updated fixture' })
  await updated.waitFor()
  await page.reload()
  await updated.getByRole('button', { name: /^(删除|Delete)$/ }).click()
  await page
    .getByRole('dialog')
    .getByRole('button', { name: /^(删除|Delete)$/ })
    .click()
  await updated.waitFor({ state: 'detached' })
  await page.reload()
  await workspace('/admin/announcements')
  await page.getByRole('heading', { name: /^(暂无公告|No announcements)$/ }).waitFor()
  assert.equal(await updated.count(), 0)
}

async function checkMobile() {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.locator('button.tools-icon.mobile').click()
  const drawer = page.locator('.mobile-nav')
  await drawer.locator('a[href="/dashboard/usage"]').click()
  await workspace('/dashboard/usage')
  await drawer.waitFor({ state: 'hidden' })
  await page.setViewportSize({ width: 1440, height: 960 })
}

const redirects = new Map([
  ['/admin/routing', '/admin/providers'],
  ['/admin/routing/new', '/admin/providers'],
  ['/admin/routing/' + groupId, '/admin/providers'],
  ['/admin/performance-analysis', '/admin/operations'],
])
const protectedPaths = [
  ...consoleRoutes.map(([path]) => path.replace('test-user', userId).replace('test-group', groupId)),
  '/admin/daily',
  '/admin/provider-plugins',
  '/dashboard/daily',
  ...labPages.map(tab => '/lab/' + tab.id),
]
const publicPaths = [
  '/',
  '/register',
  '/status',
  '/privacy-policy',
  '/guide',
  '/guide/architecture',
  '/guide/concepts',
  '/guide/strategy',
  '/guide/advanced',
  '/guide/modules',
  '/guide/faq',
  '/auth/callback',
]
let step
try {
  for (step of publicPaths) {
    await open(step)
    if (step === '/auth/callback') await page.locator('button.account').waitFor()
    await page.waitForFunction(() => document.querySelector('#app')?.innerText.trim().length > 12)
    assert.equal(new URL(page.url()).pathname, step === '/auth/callback' ? '/' : step)
  }
  console.log('Public pages and signed-out callback:', publicPaths.length)
  step = 'admin sign-in and bookmark'
  await page.goto('about:blank')
  await open('/#/admin/dashboard?source=bookmark#result')
  await login(admin)
  await workspace('/admin/dashboard')
  assert.equal(page.url(), base + '/admin/dashboard?source=bookmark#result')
  await page.reload()
  await workspace('/admin/dashboard')
  console.log('Signed in through the login form and restored the session on reload')
  for (step of protectedPaths) {
    await open(step)
    await workspace(redirects.get(step) ?? step)
    if (step.startsWith('/admin/routing/')) {
      assert.equal(new URL(page.url()).searchParams.get('group'), step.split('/').at(-1))
    }
    assert.deepEqual(errors, [], step)
  }
  step = 'create, edit and delete an announcement'
  await checkAnnouncements()
  console.log('Announcement created, changed, removed and verified after reload')
  step = 'change workspace, open settings and sign out'
  await open('/admin/dashboard')
  await workspace('/admin/dashboard')
  await profile()
  await page.locator('.profile-menu a[href="/dashboard"]').click()
  await workspace('/dashboard')
  await profile()
  await page.locator('.profile-menu a[href="/dashboard/settings"]').click()
  await workspace('/dashboard/settings')
  await logout()
  step = 'personal account cannot enter the admin console'
  await open('/admin/users')
  await login(personal)
  await workspace('/dashboard')
  await open('/admin/users')
  await workspace('/dashboard')
  assert.equal(await page.locator('a[href^="/admin/"]').count(), 0)
  step = 'mobile navigation'
  await checkMobile()
  await logout()
  await open('/dashboard')
  await page.locator('button.account').waitFor()
  assert.deepEqual(errors, [])
  console.log(
    'Verified',
    publicPaths.length + protectedPaths.length,
    'routes, mobile navigation, role boundaries and logout',
  )
} catch (error) {
  console.error('Failed at', step, 'on', new URL(page.url()).pathname, errors)
  throw error
} finally {
  await browser.close()
}

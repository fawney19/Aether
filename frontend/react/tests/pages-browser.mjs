import assert from 'node:assert/strict'
import { preview } from 'vite'
import { openBrowser } from './browser.mjs'

// Use a random loopback port and the same /Aether/ base as the Pages build.
const server = await preview({
  build: { outDir: '../dist' },
  preview: { host: '127.0.0.1', port: 0, strictPort: true },
})
try {
  const base = `http://127.0.0.1:${server.httpServer.address().port}`
  const { browser, page, errors } = await openBrowser(base)
  const root = '/Aether/'
  try {
    const bookmark = 'admin/dashboard?source=bookmark#result'
    await page.goto(root + '#/' + bookmark)
    await page.locator('button.account').click()
    await page.getByRole('button', { name: /admin@demo\./ }).click()
    await page.locator('form:has(#username) button[type=submit]').click()
    const workspace = page.locator('html[data-console="react"] #workspace')
    await workspace.waitFor()
    assert.equal(page.url(), base + root + bookmark)
    const links = await page
      .locator('a[href^="/"]')
      .evaluateAll(items => items.map(a => a.getAttribute('href')))
    assert.ok(links.includes(root + 'admin/dashboard'))
    assert.ok(links.every(href => href.startsWith(root)))
    const profile = page.getByRole('button', { name: /^(账户菜单|Account menu)$/ })
    await profile.click()
    await page.locator('.profile-menu a[href="/Aether/dashboard/settings"]').click()
    await page.waitForURL(base + root + 'dashboard/settings')
    await page.reload()
    await workspace.waitFor()
    assert.equal(page.url(), base + root + 'dashboard/settings')
    await profile.click()
    await page.locator('.profile-menu a[href="/Aether/admin/dashboard"]').waitFor()
    await page.locator('button.sign-out').click()
    await page.locator('button.account').waitFor()
    await page.reload()
    await page.locator('button.account').waitFor()
    assert.equal(page.url(), base + root)
    assert.deepEqual(errors, [])
    console.log('Verified Pages links, demo login, admin role after reload and logout')
  } finally {
    await browser.close()
  }
} finally {
  await server.close()
}

import assert from 'node:assert/strict'
import { chromium } from 'playwright-core'

export async function openBrowser(base, expected = []) {
  assert.match(base, /^http:\/\/127\.0\.0\.1:\d+$/)
  const browser = await chromium.launch(
    process.env.CHROME_BIN ? { executablePath: process.env.CHROME_BIN } : { channel: 'chrome' },
  )
  const context = await browser.newContext({
    baseURL: base,
    locale: 'zh-CN',
    reducedMotion: 'reduce',
    serviceWorkers: 'block',
    viewport: { width: 1440, height: 960 },
  })
  const errors = []
  const page = await context.newPage()
  page.setDefaultTimeout(12000)
  await context.route('**/*', route => {
    const url = new URL(route.request().url())
    return url.origin === base || ['data:', 'blob:'].includes(url.protocol) ? route.continue() : route.abort()
  })
  page.on('pageerror', error => errors.push(error.message))
  page.on('response', response => {
    if (response.status() < 400) return
    const path = new URL(response.url()).pathname
    const failure = `${response.status()} ${response.request().method()} ${path}`
    if (!expected.includes(failure)) errors.push(failure)
  })
  return { browser, page, errors }
}

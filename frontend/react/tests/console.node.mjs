import { test } from 'node:test'
import assert from 'node:assert/strict'
import { browserHref, formerLocation } from '../src/bridge/links.ts'
import { adaptNavigation, selectedPath } from '../src/console/navigation.ts'
import { catalog, skinStyles } from '../src/skins/types.ts'
import { restoreSettings, defaults, saveSettings, preferenceKey } from '../src/domain/workspace.ts'
import mono from '../src/skins/catalog/mono.ts'
import paper from '../src/skins/catalog/paper.ts'

test('old links preserve filters, handles and route-specific fragments', () => {
  assert.equal(
    formerLocation('/', '#/admin/providers?group=abc&view=routes#drawer'),
    '/admin/providers?group=abc&view=routes#drawer',
  )
  assert.equal(formerLocation('/', '#/dashboard/api-keys'), '/dashboard/api-keys')
  assert.equal(formerLocation('/', '#/admin'), '/admin/dashboard')
  assert.equal(formerLocation('/', '#/motion'), '/lab/motion')
  assert.equal(formerLocation('/', '#/lab/gateway?agent=pi'), '/lab/gateway?agent=pi')
  assert.equal(formerLocation('/', '#/home'), '/')
})
test('Pages links use the deployment base once and router paths stay relative to it', () => {
  const path = '/admin/providers?group=abc#drawer'
  for (const base of ['/Aether', '/Aether/']) {
    assert.equal(formerLocation('/Aether/', '#' + path, base), path)
    assert.equal(formerLocation('/Aether', '#/admin', base), '/admin/dashboard')
    assert.equal(formerLocation('/Aether/auth/callback', '#/admin', base), null)
    assert.equal(formerLocation('/', '#/admin', base), null)
    assert.equal(browserHref(path, base), '/Aether' + path)
    assert.equal(browserHref('/', base), '/Aether/')
    for (const href of ['https://example.org', '//example.org', '#anchor', '']) {
      assert.equal(browserHref(href, base), href)
    }
  }
  assert.equal(browserHref(path), path)
})
test('login callbacks, page anchors and off-site links are not rewritten', () => {
  for (const hash of [
    '#//example.org',
    '#section',
    '#/auth/callback',
    '#/admin\\x',
    '#/unrelated',
    '#token=foo',
  ]) {
    assert.equal(formerLocation('/', hash), null)
  }
  assert.equal(formerLocation('/auth/callback', '#/admin/users'), null)
  assert.equal(formerLocation('/admin/users', '#/dashboard'), null)
})
test('personal menus exclude admin entries, unsafe URLs and duplicate routes', () => {
  const items = [
    '/dashboard',
    '/dashboard/models',
    '/dashboard/models',
    '/admin/users',
    '//example.org',
    'https://example.org',
    '/dashboard/../admin/keys',
  ].map(href => ({ name: href, href }))
  const [view] = adaptNavigation([{ title: 'Menu', items }], false)
  assert.deepEqual(
    view.items.map(x => x.path),
    ['/dashboard', '/dashboard/models'],
  )
  assert.equal(
    selectedPath({ name: 'UserAnalysisDetail', path: '/admin/user-stats/42' }),
    '/admin/user-stats',
  )
})
test('navigation can include an active module supplied by the gateway', () => {
  const groups = adaptNavigation([{ items: [{ name: '扩展', href: '/admin/modules/extra' }] }], true)
  assert.equal(groups[0].items[0].label, '扩展')
  assert.equal(groups[0].items[0].path, '/admin/modules/extra')
})
test('skin fallbacks, contrast and density remain independent', () => {
  const { resolveSkin } = catalog([paper, mono])
  assert.equal(resolveSkin('unregistered').id, 'mono')
  assert.notEqual(
    skinStyles(mono, 'dark', 'compact')['--canvas'],
    skinStyles(mono, 'light', 'compact')['--canvas'],
  )
  assert.equal(skinStyles(paper, 'dark', 'compact')['--row-height'], '42px')
  assert.throws(() => catalog([mono, mono]))
})
test('only UI preferences survive refresh and invalid settings recover safely', () => {
  const storage = new Map()
  globalThis.localStorage = { getItem: key => storage.get(key) ?? null, setItem: (k, v) => storage.set(k, v) }
  try {
    storage.set(preferenceKey, '{')
    assert.deepEqual(restoreSettings(), defaults)
    storage.set(
      preferenceKey,
      JSON.stringify({ layout: 'missing', role: 'admin', mode: 'system', theme: 'night', tempo: 'other' }),
    )
    assert.deepEqual(restoreSettings(), { ...defaults, mode: 'system', theme: 'night' })
    const pref = { ...defaults, skin: 'paper', layout: 'split', reduced: true }
    saveSettings(pref)
    assert.deepEqual(restoreSettings(), pref)
  } finally {
    delete globalThis.localStorage
  }
})

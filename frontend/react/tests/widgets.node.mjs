import test from 'node:test'
import assert from 'node:assert/strict'
import { JSDOM } from 'jsdom'

test('React receives live row changes, keeps context and detaches old page outlets', async () => {
  const { window } = new JSDOM('<body><div id="shell"></div><div id="vue"></div></body>', {
    url: 'http://localhost/',
  })
  const names = ['document', 'window', 'Node', 'Element', 'HTMLElement', 'SVGElement', 'MutationObserver']
  for (const key of names) globalThis[key] = window[key]
  globalThis.IS_REACT_ACT_ENVIRONMENT = true
  const { createApp, reactive, nextTick, h } = await import('vue')
  const { act, createElement, createContext, useContext } = await import('react')
  const { createRoot } = await import('react-dom/client')
  const { createWidgets } = await import('../src/bridge/widgets.ts')
  const { Widgets, view } = createWidgets()
  const Site = createContext('unknown')
  const model = reactive({ rows: [{ active: true }] })
  const Item = view(({ rows }) =>
    createElement('span', null, useContext(Site) + ' ' + (rows[0].active ? 'on' : 'off')),
  )
  const app = createApp({ render: () => h(Item, { model }) })
  const root = createRoot(document.querySelector('#shell'))
  try {
    await act(async () =>
      root.render(createElement(Site.Provider, { value: 'Aether' }, createElement(Widgets))),
    )
    await act(async () => {
      app.mount('#vue')
      await nextTick()
    })
    assert.equal(document.querySelector('#vue').textContent, 'Aether on')
    await act(async () => {
      model.rows[0].active = false
      await nextTick()
    })
    assert.equal(document.querySelector('#vue').textContent, 'Aether off')
    await act(async () => {
      app.unmount()
      await nextTick()
    })
    assert.equal(document.querySelector('#vue').textContent, '')
  } finally {
    await act(async () => root.unmount())
    window.close()
    for (const key of names) delete globalThis[key]
    delete globalThis.IS_REACT_ACT_ENVIRONMENT
  }
})

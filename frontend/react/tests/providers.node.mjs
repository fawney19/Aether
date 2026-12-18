import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  providerSetup,
  providerCategory,
  firstConnection,
} from '../../src/features/providers/utils/providerReadiness.ts'
import { workspaceNavigation } from '../src/console/navigation.ts'

const provider = (extra = {}) => ({
  id: 'a',
  is_active: true,
  total_endpoints: 1,
  active_endpoints: 1,
  total_models: 1,
  active_models: 1,
  total_keys: 1,
  active_keys: 1,
  unhealthy_endpoints: 0,
  ...extra,
})

test('The next step distinguishes missing resources from inactive and unknown ones', () => {
  const empty = providerSetup(
    provider({
      total_endpoints: 0,
      active_endpoints: 0,
      total_models: 0,
      active_models: 0,
      total_keys: 0,
      active_keys: 0,
    }),
  )
  assert.equal(empty.next, 'endpoints')
  assert.deepEqual(empty.resources, { endpoints: 'missing', credentials: 'missing', models: 'missing' })
  assert.equal(providerSetup(provider({ active_keys: 0 })).resources.credentials, 'inactive')
  assert.equal(providerSetup(provider({ active_models: 2 })).resources.models, 'unknown')
  assert.equal(providerSetup(provider({ total_keys: undefined })).resources.credentials, 'unknown')
  assert.equal(providerSetup(provider({ active_endpoints: -1 })).resources.endpoints, 'unknown')
  assert.equal(providerSetup(provider({ total_keys: 0, active_keys: 0 })).next, 'credentials')
  assert.equal(providerSetup(provider({ active_models: 0 })).next, 'models')
})

test('Configuration, measured health, and endpoint key coverage are separate facts', () => {
  const configured = providerSetup(provider())
  assert.equal(configured.next, undefined)
  assert.equal(configured.measured, 0)
  const noKey = { is_active: true, active_keys: 0, health_score: 1 }
  const noMatch = providerSetup(provider({ endpoint_health_details: [noKey] }))
  assert.equal(noMatch.resources.credentials, 'unmatched')
  assert.equal(noMatch.needsReview, true)
  assert.equal(noMatch.measured, 0)
  const partial = providerSetup(
    provider({ total_endpoints: 2, active_endpoints: 2, endpoint_health_details: [noKey] }),
  )
  assert.equal(partial.resources.credentials, 'present')
  assert.equal(partial.needsReview, true)
  const degraded = providerSetup(
    provider({ endpoint_health_details: [{ is_active: true, active_keys: 1, health_score: 0.2 }] }),
  )
  assert.equal(degraded.needsReview, true)
  assert.equal(degraded.measured, 1)
  assert.equal(
    providerSetup(provider({ endpoint_health_details: [{ ...noKey, is_active: false }] })).needsReview,
    false,
  )
})

test('Explicitly paused providers stay out of the attention queue', () => {
  assert.equal(providerCategory(provider({ active_keys: 0 }), true), 'attention')
  assert.equal(providerCategory(provider({ active_keys: 0 }), false), 'paused')
  assert.equal(providerCategory(provider({ is_active: false }), true), 'paused')
  assert.equal(providerCategory(provider({ unhealthy_endpoints: 1 }), true), 'attention')
  assert.equal(providerCategory(provider(), null), 'complete')
})

test('The dashboard picks the nearest next step only from a complete snapshot', () => {
  const off = provider({ id: 'suspended', is_active: false })
  const unfinished = provider({ active_endpoints: 0, active_keys: 0, active_models: 0 })
  const closer = provider({ id: 'b', active_keys: 0, active_models: 0 })
  const failed = provider({ id: 'c', unhealthy_endpoints: 1 })
  assert.equal(firstConnection([], 5), null)
  assert.equal(firstConnection([closer], 55), null)
  assert.deepEqual(firstConnection([], 0), { kind: 'new' })
  assert.deepEqual(firstConnection([off], 1), { kind: 'paused' })
  assert.deepEqual(firstConnection([off, unfinished, closer], 3), {
    kind: 'incomplete',
    id: 'b',
    step: 'credentials',
  })
  assert.deepEqual(firstConnection([failed, closer], 2), { kind: 'review', id: 'c' })
  assert.deepEqual(firstConnection([failed, provider()], 2), { kind: 'configured' })
})

test('Admin navigation regroups allowed routes without re-adding hidden entries', () => {
  const menu = names => ({ items: names.map(name => ({ name, href: '/admin/' + name })) })
  const menus = [
    menu(['dashboard', 'usage']),
    menu(['users', 'providers', 'pool', 'keys', 'extension']),
    menu(['modules', 'system', 'providers']),
  ]
  const grouped = workspaceNavigation(menus, true, 'zh')
  assert.deepEqual(
    grouped.map(g => g.title),
    ['概览与分析', '网关接入', '运行监控', '用户与计费', '系统'],
  )
  assert.deepEqual(
    grouped.map(g => g.items.map(i => i.label)),
    [['dashboard'], ['providers', 'pool', 'extension'], ['usage'], ['users', 'keys'], ['modules', 'system']],
  )
  assert.deepEqual(
    workspaceNavigation([menu(['providers'])], true, 'en').map(g => g.title),
    ['Gateway'],
  )
  assert.equal(workspaceNavigation(menus, false, 'zh').flatMap(g => g.items).length, 0)
})

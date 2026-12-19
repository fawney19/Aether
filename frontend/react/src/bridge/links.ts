import { safeInternalNavigationPath } from '../../../src/utils/navigationSecurity.ts'

/** Preserve the existing preview's links without intercepting OAuth fragments. */
export function formerLocation(pathname: string, hash: string) {
  if (pathname !== '/' || !hash.startsWith('#/')) return null
  const value = safeInternalNavigationPath(hash.slice(1))
  if (!value) return null
  if (value === '/home' || value === '/signed-out') return '/'
  if (value === '/gateway' || value === '/admin') return '/admin/dashboard'
  if (value === '/motion' || value === '/components') return `/lab${value}`
  return /^\/(admin|dashboard|lab)(?:\/|[?#]|$)/.test(value) ? value : null
}

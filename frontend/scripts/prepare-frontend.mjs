import { resolve } from 'node:path'
import { ensureDependencies, frontendRoot } from './dependencies.mjs'

// The React console shares the router, API and Vue components of the parent
// package. Keep their different Tailwind versions in separate lockfiles.
ensureDependencies(frontendRoot, ['vite', 'vue-tsc'])
if (!process.argv.includes('--vue')) {
  ensureDependencies(resolve(frontendRoot, 'react'), ['vite'])
}
if (!process.argv.includes('--dependencies-only')) await import('./sync-vscodex.mjs')

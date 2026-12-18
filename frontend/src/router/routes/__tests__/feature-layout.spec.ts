import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { dirname, relative, resolve } from 'node:path'
import ts from 'typescript'
import { describe, expect, it } from 'vitest'
import { parse } from 'vue/compiler-sfc'

const src = resolve(process.cwd(), 'src')
const root = resolve(src, 'features')
const entries = readdirSync(root, { recursive: true, withFileTypes: true })
const directories: string[] = []
const files: string[] = []
for (const entry of entries) {
  const name = relative(root, resolve(entry.parentPath, entry.name)).replaceAll('\\', '/')
  if (entry.isDirectory()) directories.push(name)
  else if (entry.isFile()) files.push(name)
}
const modules = files.filter(path => path.endsWith('.ts') && !path.includes('/__tests__/'))

function exportedComposables(file: string) {
  const source = ts.createSourceFile(file, readFileSync(resolve(root, file), 'utf8'), ts.ScriptTarget.Latest)
  const names: string[] = []
  for (const node of source.statements) {
    if (!ts.canHaveModifiers(node) || !ts.getModifiers(node)?.some(m => m.kind === ts.SyntaxKind.ExportKeyword)) continue
    if (ts.isFunctionDeclaration(node) && node.name) names.push(node.name.text)
    if (ts.isVariableStatement(node)) {
      for (const declaration of node.declarationList.declarations) {
        if (ts.isIdentifier(declaration.name)) names.push(declaration.name.text)
      }
    }
  }
  return names.filter(name => /^use[A-Z]/.test(name))
}

function imports(file: string) {
  const source = readFileSync(file, 'utf8')
  const scripts = file.endsWith('.vue') ? parse(source, { filename: file }).descriptor : undefined
  const code = scripts ? [scripts.script?.content, scripts.scriptSetup?.content].join('\n') : source
  return ts.preProcessFile(code).importedFiles.map(ref => ref.fileName)
}

function featureDependencies(file: string) {
  return imports(file)
    .filter(spec => spec.startsWith('@/') || spec.startsWith('.'))
    .map(spec => spec.startsWith('@/') ? resolve(src, spec.slice(2)) : resolve(dirname(file), spec))
    .map(target => relative(src, target).replaceAll('\\', '/'))
    .filter(path => path === 'features' || path.startsWith('features/'))
}

describe('feature directory conventions', () => {
  it('uses kebab-case directories and keeps pages and components separate', () => {
    for (const directory of directories) {
      const name = directory.split('/').pop()
      if (name !== '__tests__') expect(name, directory).toMatch(/^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/)
    }
    for (const file of files.filter(path => path.endsWith('.vue'))) {
      expect(file).toMatch(/^[^/]+\/(?:pages|components(?:\/[^/]+)*)\/[A-Z][A-Za-z0-9]*\.vue$/)
    }
  })

  it('keeps TypeScript modules in their feature subdirectory and uses lowerCamelCase', () => {
    for (const file of modules) {
      const [, section] = file.split('/')
      expect(file).toMatch(/^[^/]+\/(?:types\.ts|(?:[^/]+\/)+[a-z][a-zA-Z0-9]*(?:\.worker)?\.ts)$/)
      expect(['pages', 'components'], file).not.toContain(section)
    }
  })

  it('matches composable filenames to their exported functions', () => {
    for (const file of modules) {
      const composables = exportedComposables(file)
      if (file.includes('/composables/')) {
        expect(composables, file).toContain(file.split('/').pop()?.slice(0, -3))
      } else {
        expect(composables, file).toEqual([])
      }
    }
  })

  it('uses lowerCamelCase for application TypeScript files outside features', () => {
    for (const entry of readdirSync(src, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile() || !entry.name.endsWith('.ts') || entry.name.endsWith('.d.ts')) continue
      const path = relative(src, resolve(entry.parentPath, entry.name)).replaceAll('\\', '/')
      if (path.startsWith('features/') || path.startsWith('tests/') || path.split('/').includes('__tests__')) continue
      expect(entry.name, path).toMatch(/^[a-z][a-zA-Z0-9]*(?:\.worker)?\.ts$/)
    }
  })

  it('keeps dashboards and analytics independent of each other', () => {
    for (const file of files) {
      const domain = file.split('/')[0]
      if (!['analytics', 'dashboard'].includes(domain) || file.includes('/__tests__/')) continue
      if (!/\.(ts|vue)$/.test(file)) continue
      const other = domain === 'dashboard' ? 'analytics' : 'dashboard'
      const dependencies = featureDependencies(resolve(root, file))
      expect(dependencies.filter(path => path.split('/')[1] === other), file).toEqual([])
    }
  })

  it('keeps the request body worker independent of Vue and the translation catalog', () => {
    const pending = [resolve(root, 'usage/utils/bodyDocument.worker.ts')]
    const visited = new Set<string>()
    while (pending.length) {
      const file = pending.pop()
      if (!file || visited.has(file)) continue
      visited.add(file)
      for (const spec of imports(file)) {
        expect(spec, file).not.toMatch(/^(vue|vue-router|pinia|@\/i18n)(\/|$)/)
        if (!spec.startsWith('.') && !spec.startsWith('@/')) continue
        const target = spec.startsWith('@/') ? resolve(src, spec.slice(2)) : resolve(dirname(file), spec)
        expect(relative(src, target).replaceAll('\\', '/'), file).not.toMatch(/^i18n(\/|$)/)
        const dependency = [target, `${target  }.ts`, resolve(target, 'index.ts')].find(path => path.endsWith('.ts') && existsSync(path))
        if (dependency) pending.push(dependency)
      }
    }
  })

  it('keeps shared components, API contracts and utilities independent of features', () => {
    for (const group of ['api', 'components', 'composables', 'lib', 'types', 'utils']) {
      const directory = resolve(src, group)
      for (const name of readdirSync(directory, { recursive: true })) {
        const file = name.toString().replaceAll('\\', '/')
        if (!/\.(ts|vue)$/.test(file) || file.split('/').includes('__tests__')) continue
        expect(featureDependencies(resolve(directory, file)), file).toEqual([])
      }
    }
  })
})

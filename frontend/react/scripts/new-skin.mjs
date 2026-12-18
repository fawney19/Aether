import { readdir, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { basename } from 'node:path'
import { format, resolveConfig } from 'prettier'
import { catalog } from '../src/skins/types.ts'

export async function addSkin(id, title, target = new URL('../src/skins/catalog/', import.meta.url)) {
  if (!/^[a-z][a-z0-9-]{0,39}$/.test(id ?? '') || !title?.trim()) {
    throw new Error('用法 npm run skin:new -- mist 雾白。标识应以小写字母开头，可含数字和短横线。')
  }
  const names = (await readdir(target)).filter(path => path.endsWith('.ts'))
  const existing = await Promise.all(
    names.map(async file => (await import(new URL(file, target).href)).default),
  )
  if (existing.some(s => s.id === id || s.title === title.trim()))
    throw new Error('已有同名皮肤，请更换标识和名称。')
  const order = Math.max(0, ...existing.map(s => s.order)) + 1
  const skin = {
    id,
    title: title.trim(),
    subtitle: '雾蓝 · 柔和边界',
    order,
    sample: ['#ebf2fe', '#bac9e6', '#4365ae'],
    header: 'rule',
    marker: 'line',
    timeScale: 1,
    curve: [0.22, 0.68, 0.24, 1],
    common: { 'r-panel': '12px', 'r-control': '7px', 'nav-radius': '7px' },
    light: {
      canvas: '#f4f6fc',
      surface: '#fff',
      rail: '#eff3fc',
      line: '#dbe2ef',
      active: '#3c59a1',
      action: '#405ea6',
      'on-action': '#fff',
      'nav-active': '#dae5fb',
      'nav-text': '#294685',
      openai: '#336599',
      claude: '#b45437',
      gemini: '#6761c0',
    },
    dark: {
      canvas: '#0e1220',
      surface: '#171d32',
      rail: '#12182b',
      line: '#2e3855',
      active: '#afc5ff',
      action: '#baccff',
      'on-action': '#182447',
      'nav-active': '#273459',
      'nav-text': '#c8d8ff',
      openai: '#87c7e1',
      claude: '#f2a587',
      gemini: '#a8acfe',
    },
  }
  catalog([...existing, skin])
  const file = new URL(id + '.ts', target)
  const source =
    "import type { Skin } from '../types'\n\nexport default " + JSON.stringify(skin) + ' satisfies Skin\n'
  const formatted = await format(source, {
    ...(await resolveConfig(fileURLToPath(file))),
    parser: 'typescript',
  })
  await writeFile(file, formatted, { flag: 'wx' })
  return basename(fileURLToPath(file))
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const file = await addSkin(process.argv[2], process.argv.slice(3).join(' '))
    console.log('已创建 src/skins/catalog/' + file + '，可在控制台右上角「外观」切换。')
  } catch (error) {
    console.error(error.message)
    process.exitCode = 1
  }
}

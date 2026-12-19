import { fileURLToPath } from 'node:url'
import { execFileSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { dirname, resolve } from 'node:path'
import { compile, optimize } from '@tailwindcss/node'
import react from '@vitejs/plugin-react'
import vue from '@vitejs/plugin-vue'
import { defineConfig, loadEnv, type Plugin, type ProxyOptions } from 'vite'

const root = dirname(fileURLToPath(import.meta.url))
const shared = resolve(root, '..')
const fromShared = createRequire(resolve(shared, 'package.json'))

// Compile the HeroUI entry with its own Tailwind version. Existing SFCs still
// use the project's PostCSS stack, including their scoped @apply rules.
function heroStyles(): Plugin {
  return {
    name: 'aether:hero-styles',
    enforce: 'pre',
    async transform(css, id) {
      if (!id.endsWith('/src/styles/heroui.css')) return
      const compiler = await compile(css, {
        base: dirname(id),
        onDependency: file => this.addWatchFile(file),
      })
      const output = optimize(compiler.build([]), { file: id, minify: false }).code
      return output.replace(/@layer (theme|base|components|utilities)\b/g, '@layer hero-$1')
    },
  }
}

function version() {
  const value = process.env.AETHER_BUILD_VERSION || process.env.AETHER_VERSION
  if (value) return value.replace(/^v/, '')
  try {
    return execFileSync('git', ['describe', '--tags', '--match', 'v[0-9]*', '--always', '--dirty'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    })
      .trim()
      .replace(/^v/, '')
  } catch {
    return '0.0.0.dev0'
  }
}

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, resolve(shared, '..'), '')
  const port = process.env.APP_PORT || env.APP_PORT || '8084'
  if (!/^\d+$/.test(port) || +port < 1 || +port > 65535) throw Error('Invalid APP_PORT')
  const proxy: Record<string, ProxyOptions> = {}
  for (const prefix of ['/api/', '/v1/', '/v1beta/', '/_gateway/', '/health']) {
    proxy[prefix] = {
      target: `http://127.0.0.1:${port}`,
      changeOrigin: true,
      ws: prefix === '/api/' || prefix === '/_gateway/',
    }
  }
  const tw3 = fromShared('tailwindcss')
  const twConfig = fromShared('tailwindcss/loadConfig')(resolve(shared, 'tailwind.config.js'))
  return {
    base: process.env.GITHUB_PAGES === 'true' ? '/Aether/' : '/',
    plugins: [heroStyles(), vue() as Plugin, react({ include: /\.tsx$/ })],
    publicDir: resolve(shared, 'public'),
    envDir: shared,
    define: { __APP_VERSION__: JSON.stringify(version()) },
    resolve: {
      alias: { '@': resolve(shared, 'src') },
      dedupe: ['vue', 'pinia', 'vue-router', 'react', 'react-dom', 'chart.js'],
    },
    css: {
      postcss: {
        plugins: [
          tw3({
            ...twConfig,
            content: [
              resolve(shared, 'index.html'),
              resolve(shared, 'src/**/*.{vue,ts,js}'),
              resolve(root, 'src/**/*.vue'),
            ],
          }),
          fromShared('autoprefixer')(),
        ],
      },
    },
    server: { fs: { allow: [shared] }, host: '127.0.0.1', port: 5187, strictPort: true, proxy },
    preview: { host: '127.0.0.1', port: 4187, strictPort: true, proxy },
    build: {
      target: 'es2022',
      chunkSizeWarningLimit: 1000,
      rollupOptions: {
        output: {
          manualChunks: {
            'vue-runtime': ['vue', 'vue-router', 'pinia'],
            'react-runtime': ['react', 'react-dom/client'],
            charts: ['chart.js', 'vue-chartjs'],
          },
        },
      },
    },
  }
})

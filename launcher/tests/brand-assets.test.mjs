import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { build } from 'vite'

test('Absidian header and splash load the packaged SVG under self-only image policy', async () => {
  const logo = readFileSync(new URL('../src/absidian.svg', import.meta.url), 'utf8')
  const shell = readFileSync(new URL('../src/shell.ts', import.meta.url), 'utf8')
  const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8')
  const header = shell.match(/import absidianLogo from ['"]([^'"]+)['"]/)[1]
  const splash = html.match(/class="boot-splash-mark" src="([^"]+)"/)[1]
  const result = await build({
    configFile: false, publicDir: false, logLevel: 'silent',
    plugins: [{
      name: 'brand-test',
      resolveId(id) { if (id === 'logo-check.html') return process.cwd().replaceAll('\\', '/') + '/logo-check.html' },
      load(id) {
        if (id.endsWith('/logo-check.html')) return `<img src="${splash}"><script type="module">import src from "${header.replace(/^\.\//, '/src/')}"; document.body.dataset.mark = src</script>`
      },
    }],
    build: { write: false, rollupOptions: { input: 'logo-check.html' } },
  })
  const svg = result.output.find(o => o.fileName.endsWith('.svg'))
  assert.ok(svg, 'the logo must be emitted as an SVG asset')
  assert.equal(Buffer.from(svg.source).toString(), logo)
  const page = result.output.find(o => o.fileName.endsWith('.html')).source
  const js = result.output.find(o => o.type === 'chunk' && o.isEntry).code
  for (const source of [page, js]) {
    assert.ok(source.includes(svg.fileName))
    assert.ok(!source.includes('data:image/svg+xml'))
  }
})

import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import {
  PALETTE_PRESETS, buildThemeForPreset, getPreset, resolveEffectiveTokens,
  selectAbsidianBrand, visiblePalettePresets,
} from '../src/palette.ts'

const css = file => readFileSync(new URL('../src/' + file, import.meta.url), 'utf8')
const rgb = hex => hex.match(/[a-f0-9]{2}/gi).map(pair => parseInt(pair, 16) / 255)
const mix = (a, b, weight) => a.map((channel, i) => channel * weight + b[i] * (1 - weight))

function luminance(rgb) {
  const [r, g, b] = rgb.map(c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

function readable(label, foreground, background) {
  const a = luminance(foreground)
  const b = luminance(background)
  const contrast = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
  assert.ok(contrast >= 4.5, label + ' contrast ' + contrast.toFixed(2))
}

test('theme defaults keep descriptions and warnings readable on their actual surfaces', () => {
  const themes = css('theme.css')
  for (const { id, tokens } of PALETTE_PRESETS) {
    const rules = themes.split(`[data-theme="${id}"] {`)[1].split('}')[0]
    for (const [key, value] of Object.entries(tokens)) assert.ok(rules.includes(`--${key}: ${value};`), id + ' ' + key)
    const page = mix(rgb(tokens['bg-elevated']), rgb(tokens.surface), 0.82)
    const muted = rgb(tokens['fg-muted'])
    const warn = rgb(tokens.warn)
    readable(id + ' page', muted, page)
    readable(id + ' raised', muted, rgb(tokens.surface))
    readable(id + ' log', warn, rgb(tokens.bg))
    readable(id + ' experimental', warn, mix(warn, page, 0.09))
    // Hovered log rows sit on the surface token.
    readable(id + ' log hover warning', warn, rgb(tokens.surface))
    readable(id + ' log error', rgb(tokens.danger), rgb(tokens.bg))
    readable(id + ' log hover error', rgb(tokens.danger), rgb(tokens.surface))
  }
})

test('both support links use opaque official brand ink on readable resting and hover backgrounds', () => {
  const shell = css('shell.css')
  const link = shell.split('\n.rail-link {')[1].split('}')[0]
  assert.match(link, /color: var\(--link-fg\);/)
  for (const selector of ['.rail-link', '.rail-link.kofi']) {
    const rules = shell.split('\n' + selector + ' {')[1].split('}')[0]
    const fg = rules.split('--link-fg: ')[1].split(';')[0]
    for (const key of ['--link-bg', '--link-hi']) {
      const color = rules.split(key + ': ')[1].split(';')[0]
      readable(selector + ' ' + key, rgb(fg), rgb(color))
    }
  }
  for (const tag of ['strong', 'small']) {
    const rules = shell.split('\n.rail-link-text ' + tag + ' {')[1].split('}')[0]
    assert.doesNotMatch(rules, /opacity:|color:|text-overflow: ellipsis/)
  }
})

test('Absidian substitutes the default palette only and keeps saved colors portable', () => {
  const upstream = getPreset('ember')
  const theme = buildThemeForPreset('ember')
  try {
    selectAbsidianBrand('Absidian 0.1.8 CPU & Memory')
    const violet = getPreset('ember')
    assert.equal(violet.name, 'Absidian')
    assert.deepEqual(buildThemeForPreset('ember'), theme)
    assert.deepEqual(visiblePalettePresets().filter(p => p.id !== 'ember'), PALETTE_PRESETS.filter(p => p.id !== 'ember'))
    const rules = css('theme.css').split('[data-brand="absidian"][data-theme="ember"] {')[1].split('}')[0]
    for (const [key, value] of Object.entries(violet.tokens)) assert.ok(rules.includes(`--${key}: ${value};`), key)
    readable('Absidian text', rgb(violet.tokens['fg-muted']), rgb(violet.tokens.surface))
    readable('Absidian primary', rgb(violet.tokens['accent-fg']), rgb(violet.tokens.accent))
    assert.equal(resolveEffectiveTokens(theme).accent, '#BEA7F2')
    assert.equal(resolveEffectiveTokens({ ...theme, colors: { accent: '#654321' } }).accent, '#654321')
  } finally {
    selectAbsidianBrand(undefined)
  }
  assert.equal(getPreset('ember'), upstream)
})

import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'
import { readFileSync } from 'node:fs'
import test from 'node:test'

registerHooks({
  resolve(specifier, context, next) {
    return next(['./controls', './budget'].includes(specifier) ? specifier + '.ts' : specifier, context)
  },
})
const { recommend30 } = await import('../src/auto-tune.ts')
const gb = 2 ** 30
const hw = { physicalCores: 6, logicalCores: 12, ramBytes: 16 * gb, vramBytes: 8 * gb,
  vendorId: 0x10de, gpu: 'GeForce RTX 3050', arch: 'ampere', driverVersion: '1.0', displayWidth: 1920, displayHeight: 1080 }
const cfg = { launch: { console: 'series-x', resolution: 'default', dlssInt8: 'off', dlssPreset: 'default' },
  profiles: {}, activeProfile: 'Default' }

test('6C12T keeps 30 real frames and does not change FG, input or paths', () => {
  const values = { frame_rate: '60', frame_generation: '2x', neural_rendering: 'on', reflex: 'on' }
  const before = JSON.stringify([cfg, values])
  const p = recommend30(hw, cfg, values)
  assert.equal(p.action.console, 'series-s')
  assert.equal(p.action.trees, 1)
  assert.equal(p.action.settings.frame_rate, '30')
  assert.equal(p.action.settings.traffic_density, '75%')
  assert.equal(p.action.settings.upscaler, 'dlss')
  assert.equal(p.action.settings.upscaler_mode, 'quality')
  assert.equal(p.action.settings.neural_rendering, 'off')
  assert.equal(p.action.settings.frame_generation, undefined)
  assert.equal(p.action.settings.reflex, undefined)
  assert.equal(p.action.settings.texture_detail, 'full')
  assert.equal(JSON.stringify([cfg, values]), before)
})

test('thread, RAM and output costs affect proposals independently', () => {
  const big = { ...hw, logicalCores: 16, physicalCores: 8, ramBytes: 32 * gb, vramBytes: 16 * gb, arch: 'ada', gpu: 'RTX 4070 Ti SUPER' }
  const plan = h => recommend30(h, cfg, {}).action
  assert.equal(plan(big).trees, 2)
  assert.equal(plan(big).console, 'series-x')
  assert.equal(plan(big).settings.draw_scale, '100%')
  assert.equal(plan({ ...big, logicalCores: 6, physicalCores: 6 }).settings.draw_scale, '70%')
  assert.equal(plan({ ...big, ramBytes: 8 * gb }).settings.crowd_density, '50%')
  assert.equal(plan({ ...hw, displayWidth: 2560, displayHeight: 1440 }).settings.upscaler_mode, 'balanced')
  assert.equal(plan({ ...hw, vendorId: 0x1002, gpu: 'Radeon', arch: 'rdna2' }).settings.upscaler, 'fsr')
  assert.equal(plan({ ...hw, gpu: 'GTX 1660', arch: 'turing' }).settings.upscaler, 'default')
  assert.equal(plan({ ...big, physicalCores: undefined, ramBytes: undefined }).trees, 1)
})

test('a measured budget only applies to the matching driver and device', () => {
  const last = { schema: 1, gpu: hw.gpu, driverVersion: hw.driverVersion, windows: 5, medianBudgetMb: 4800 }
  assert.ok(recommend30(hw, cfg, {}, last).spare < 0)
  assert.ok(recommend30(hw, cfg, {}, { ...last, driverVersion: '0' }).spare > 0)
  assert.ok(recommend30(hw, { ...cfg, launch: { ...cfg.launch, cardBudget: 3600 } }, {}).spare < 0)
  assert.equal(recommend30(undefined, cfg, {}), undefined)
  assert.equal(recommend30({ ...hw, vramBytes: null }, cfg, {}), undefined)
  assert.equal(recommend30({ ...hw, logicalCores: 0 }, cfg, {}), undefined)
  assert.equal(recommend30(hw, { ...cfg, linux: { pins: {} } }, {}), undefined)
})

test('unique profile names preserve the outgoing profile', () => {
  const existing = { ...cfg, profiles: { 'auto 30': {}, 'Before Auto 30': {} } }
  const { action } = recommend30(hw, existing, {})
  assert.equal(action.profile, 'Auto 30 (2)')
  assert.equal(action.backup, 'Before Auto 30 (2)')
  assert.equal(recommend30(hw, { ...existing, activeProfile: 'Home' }, {}).action.backup, 'Home')
})

test('all recommended distances and density values are accepted by the game', () => {
  const source = readFileSync(new URL('../../crates/larp-game/src/settings.rs', import.meta.url), 'utf8')
  const options = name => [...source.split('const ' + name + ':')[1].split('];')[0].matchAll(/c\("([0-9]+%)"/g)].map(m => m[1])
  const draw = options('DRAW_SCALE'), density = options('DENSITY_SCALE')
  for (const [physicalCores, logicalCores] of [[4, 8], [6, 6], [8, 8], [6, 12], [8, 16]]) {
    const { settings } = recommend30({ ...hw, physicalCores, logicalCores, ramBytes: 32 * gb }, cfg, {}).action
    assert.ok(draw.includes(settings.draw_scale))
    for (const key of ['crowd_density', 'traffic_density']) assert.ok(density.includes(settings[key]))
  }
})

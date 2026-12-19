import { evaluateConfigFit, type VramObserved } from './budget'
import { outputSize } from './controls'
import type { Config, Hardware, Values } from './types'

export interface AutoProfile {
  profile: string
  backup: string
  console: 'series-x' | 'series-s'
  trees: 1 | 2
  settings: Values
}

function freeName(base: string, config: Config) {
  const used = new Set([config.activeProfile, ...Object.keys(config.profiles)].map(n => n.toLowerCase()))
  let name = base
  for (let i = 2; used.has(name.toLowerCase()); i++) name = base + ' (' + i + ')'
  return name
}

// A conservative starting point, not a frame-time prediction. Keep display,
// generation, device budgets, input and upscale provider overrides independent.
export function recommend30(hw: Hardware | undefined, cfg: Config, current: Values, observed?: VramObserved) {
  if (cfg.linux || !hw || !hw.vramBytes || !Number.isFinite(hw.vramBytes) || hw.vramBytes <= 0 ||
      !Number.isSafeInteger(hw.logicalCores) || hw.logicalCores < 1) return
  const gb = (bytes?: number | null) => bytes && bytes > 0 && Number.isFinite(bytes) ? bytes / 2 ** 30 : 0
  const ram = gb(hw.ramBytes)
  const vram = gb(hw.vramBytes)
  const threads = hw.logicalCores
  const cores = hw.physicalCores && Number.isInteger(hw.physicalCores) && hw.physicalCores > 0 &&
    hw.physicalCores <= threads ? hw.physicalCores : 0
  const small = threads <= 6 || (cores > 0 && cores < 6) || (ram > 0 && ram < 12)
  const large = cores >= 8 && threads >= 16 && ram >= 23
  const draw = small ? 70 : large ? 100 : 80
  const density = small ? 50 : large ? 100 : threads >= 12 ? 75 : 65
  const nvidia = hw.vendorId === 0x10de
  const provider = nvidia && (/\bRTX\b/i.test(hw.gpu ?? '') || ['ampere', 'ada', 'blackwell'].includes(hw.arch))
    ? 'dlss' : hw.vendorId === 0x1002 ? 'fsr' : 'default'
  const high = vram >= 11.5 && ram >= 15 && !small
  const presets: AutoProfile['console'][] = high ? ['series-x', 'series-s'] : ['series-s']
  const profile = freeName('Auto 30', cfg)
  const backup = cfg.activeProfile === 'Default' ? freeName('Before Auto 30', cfg) : cfg.activeProfile
  const candidates = []
  for (const tier of presets) {
    const size = outputSize(tier, cfg.launch.resolution, hw, cfg.launch.ultrawide)
    const [w, h] = size.split('x').map(Number)
    if (!(w > 0 && h > 0 && w <= 65535 && h <= 65535)) return
    const pixels = w * h
    // Do not start at performance scaling on a 1080p monitor.
    const modest = vram < 9.5 || hw.arch === 'turing' || /\b(?:3050|4050|5050|6500|6600)\b/.test(hw.gpu ?? '')
    const modes = ['quality', 'balanced', 'performance']
    const start = pixels > 5e6 ? (modest ? 2 : 1) : pixels > 2.4e6 && modest ? 1 : 0
    const textures = ['full', '1 level down', '2 levels down']
    const trees: 1 | 2 = large && vram >= 11.5 && tier === 'series-x' ? 2 : 1
    for (const [level, texture] of textures.entries()) {
      for (let i = start; i < modes.length; i++) {
        const settings: Values = {
          frame_rate: '30', upscaler: provider, upscaler_mode: modes[i], texture_detail: texture,
          draw_scale: draw + '%', lod_scale: 'default', traffic_density: density + '%', crowd_density: density + '%',
        }
        if (tier === 'series-s' || vram < 12) {
          for (const key of ['neural_rendering', 'ray_reconstruction']) {
            if (current[key] === 'on') settings[key] = 'off'
          }
        }
        const launch = { ...cfg.launch, console: tier, treeLod: trees }
        const fit = evaluateConfigFit(hw, { ...cfg, launch }, { ...current, ...settings }, observed)
        const spare = fit.budget_gb - fit.estimated_gb
        const score = (tier === 'series-x' ? 3 : 0) - 2 * level - (i - start) * (pixels <= 2.4e6 ? 3 : 1)
        const action: AutoProfile = { profile, backup, console: tier, trees, settings }
        candidates.push({ action, fit, score, spare, size, cores, ram, threads })
      }
    }
  }
  // Prefer texture and image quality within the launcher's existing safety
  // margin; when nothing fits show the least expensive option and a warning.
  const safe = candidates.filter(c => c.spare >= Math.max(0.375, c.fit.budget_gb / 16))
  if (safe.length) return safe.sort((a, b) => b.score - a.score || b.spare - a.spare)[0]
  return candidates.sort((a, b) => b.spare - a.spare || b.score - a.score)[0]
}

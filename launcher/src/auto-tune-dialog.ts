import { recommend30 } from './auto-tune'
import { setNotice } from './feedback'
import { t } from './i18n'
import { editProfile, profileEditBlocked } from './profiles'
import { tx } from './render'
import { state } from './state'
import { esc } from './ui'

function selection() {
  return recommend30(state.hardware, state.config, { ...state.values, ...state.pendingSettingWrites }, state.vramObserved)
}

export async function previewAutoTune() {
  if (state.config.linux) return
  if (profileEditBlocked() || !state.settingsLoaded || state.hardwarePending || !state.config.paths.dataDir) {
    setNotice(t('Choose a data folder and wait for active tasks to finish.'), true)
    return
  }
  const plan = selection()
  if (!plan) {
    setNotice(t('Could not read the CPU, GPU memory or resolution. Your settings are unchanged.'), true)
    return
  }
  const { action, cores, ram, threads, fit, size, spare } = plan
  const { settings: s } = action
  const context = () => JSON.stringify([state.config.activeProfile, state.config.paths.dataDir, state.config.launch, state.values])
  const before = context()
  const modal = document.createElement('dialog')
  modal.className = 'version-picker auto-tune-dialog'
  modal.setAttribute('aria-labelledby', 'auto-tune-heading')
  const row = (label: string, value: string) => `<dt>${tx(label)}</dt><dd>${esc(value)}</dd>`
  const texture = s.texture_detail === 'full' ? t('Full') : s.texture_detail === '1 level down' ? t('Half') : t('Quarter')
  const mode = s.upscaler_mode === 'quality' ? t('Quality') : s.upscaler_mode === 'balanced' ? t('Balanced') : t('Performance')
  const device = [state.hardware?.gpu, cores ? t('{0} cores, {1} threads', cores, threads) : t('{0} threads', threads),
    ram ? t('{0} GB RAM', Math.round(ram)) : ''].filter(Boolean).join(' · ')
  const provider = s.upscaler === 'default' ? t('Auto') : s.upscaler.toUpperCase()
  const memory = t('{0} of {1} GB', fit.estimated_gb.toFixed(1), fit.budget_gb.toFixed(1))
  const warning = spare < 0 ? t('Estimated VRAM use exceeds the budget. Lower the output resolution before applying.')
    : spare < Math.max(0.375, fit.budget_gb / 16) ? t('Little VRAM headroom. Textures may soften in busy areas.') : ''
  modal.innerHTML = `<form method="dialog">
    <h2 id="auto-tune-heading">${tx('Auto-tune for 30 FPS')}</h2>
    <p>${esc(device)}</p>
    <dl>
      ${row('Resolution', (action.console === 'series-x' ? 'Series X' : 'Series S') + ' · ' + size)}
      ${row('Upscaler', provider + ' · ' + mode)}
      ${row('Texture detail', texture)}
      ${row('Draw distance', t('{0} · trees {1}×', s.draw_scale, action.trees))}
      ${row('Pedestrians and traffic', s.crowd_density)}
      ${row('Estimated VRAM', memory)}
    </dl>
    <p>${tx('Balanced CPU profile, automatic recording threads and pipeline prediction. Frame generation stays unchanged.')}</p>
    ${s.neural_rendering || s.ray_reconstruction ? '<p>' + tx('Disable to save memory') + ' · ' +
      [s.neural_rendering && tx('Neural rendering'), s.ray_reconstruction && tx('Ray Reconstruction')].filter(Boolean).join(', ') + '</p>' : ''}
    ${warning ? '<p role="alert">' + esc(warning) + '</p>' : ''}
    <p>${tx('Create “{0}”. To restore your settings, select “{1}” in Profiles.', action.profile, action.backup)}</p>
    <div class="version-actions">
      <button class="btn" type="submit" value="cancel" autofocus>${tx('Cancel')}</button>
      <button class="btn primary" type="submit" value="apply"${spare < 0 ? ' disabled' : ''}>${tx('Create profile')}</button>
    </div>
  </form>`
  document.body.append(modal)
  const confirmed = await new Promise<boolean>(resolve => {
    modal.addEventListener('close', () => {
      modal.remove()
      resolve(modal.returnValue === 'apply')
    }, { once: true })
    modal.showModal()
  })
  if (!confirmed || spare < 0) return
  if (profileEditBlocked() || !state.settingsLoaded || context() !== before ||
      JSON.stringify(plan) !== JSON.stringify(selection())) {
    setNotice(t('Settings changed. Review the recommendation again.'), true)
    return
  }
  await editProfile({ kind: 'auto_tune', name: action })
}

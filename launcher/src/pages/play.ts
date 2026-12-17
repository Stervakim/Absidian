import { invoke } from '@tauri-apps/api/core'
import { backendText } from '../backend-text'
import { icons, segmentedTitleControls } from '../controls'
import { updateFrameMetrics } from '../frameMetrics'
import { graphicsPresets, matchesPreset, presetOverrides } from '../graphics-presets'
import { getLanguage, t } from '../i18n'
import { compressTexturesButton, compressTexturesNotice } from '../ntc-compression'
import {
  compactGpuName,
  displayChoice,
  el,
  formatBytes,
  formatDuration,
  frameGenerationOptions,
  getFieldDimState,
  isNvidiaGpu,
  renderResolutionSelectHtml,
  renderSegmentedHtml,
  renderUpscalerModeSelectHtml,
  replaceContent,
  runtimeNote,
  selectedRuntimes,
  settingValue,
  tx,
} from '../render'
import { ntcPhase, playWhenDone, shadersReady, textureWarmLabel, textureWarmResult } from '../preparation'
import { ShaderStats } from '../shaderStats'
import { renderProfileSelect } from '../profiles'
import { state } from '../state'
import { type LogLine, type ProcessKind } from '../types'
import { esc } from '../ui'
import { type Page, views } from '../views'
import { renderFitHint } from '../vram-fit'
import { firstRunSubtitle, renderFirstRunSetup, showFirstRun, updateFirstRunActions } from './first-run'

function resetLiveMetrics(kind: ProcessKind): void {
  state.telemetry = { startedAt: Date.now(), fps: null, frameMs: null }
  if (kind === 'play') state.shaderResult = undefined
  if (kind === 'shaders') {
    state.shaderStats = new ShaderStats()
    state.shaderResult = undefined
  }
}

function ingestLogMetrics(line: LogLine): void {
  const text = line.text
  if (isPlaying()) {
    updateFrameMetrics(state.telemetry, text)
  }
  if (state.process?.active && state.process.kind === 'shaders' && state.shaderStats.ingest(text)) updateShaderDrawer()
}

function updateShaderDrawer(): void {
  const result = el('shader-result')
  const summary = el('shader-result-text')
  if (result && summary) {
    result.hidden = !state.shaderResult || !!state.process?.active || (state.firstRunPending && state.shaderResult.interrupted)
    if (state.shaderResult) summary.textContent = state.shaderStats.summary(state.shaderResult.interrupted, t, getLanguage())
  }
  const textureResult = el('texture-warm-result')
  if (textureResult) {
    const status = state.shaderResult?.textureCacheV2
    textureResult.hidden = !status
    textureResult.textContent = status ? textureWarmResult(status, getLanguage()) : ''
  }
  const drawer = el('shader-drawer')
  const show = !!state.process?.active && state.process.kind === 'shaders'
  if (drawer) drawer.hidden = !show
  const limitEl = el('shader-compile-limit')
  if (limitEl) {
    const limit = show ? state.shaderStats.compileLimit : null
    const notice = !limit ? '' : limit.reason === 'commit'
      ? state.boot?.platform?.requiredChecks.includes('setup')
        ? t('Memory is low. Worker limit reduced to {0}.', limit.workers)
        : t('Windows is near its commit limit. Worker limit reduced to {0}.', limit.workers)
      : t('Available RAM is low. Worker limit reduced to {0}.', limit.workers)
    limitEl.hidden = !notice
    if (limitEl.textContent !== notice) limitEl.textContent = notice
  }
  if (!show || !state.process) return

  const msgEl = el('shader-msg')
  const pctEl = el('shader-pct')
  const track = el('shader-track')
  const fill = el('shader-fill')
  const cTrans = el('shader-c-translated')
  const cCached = el('shader-c-cached')
  const cPipes = el('shader-c-pipelines')
  const cElapsed = el('shader-c-elapsed')

  const texture = state.process.textureCacheV2?.phase === 'preparing' ? state.process.textureCacheV2 : undefined
  const label = el('shader-counter-label')
  if (label) label.textContent = t(state.shaderStats.label)
  const shaderDone = state.process.done ?? state.shaderStats.done
  const shaderTotal = state.process.total ?? state.shaderStats.total
  const done = texture ? texture.done : shaderDone
  const total = texture ? texture.total : shaderTotal
  const hasDeterminate = done != null && total != null && total > 0
  const pct = hasDeterminate ? Math.min(100, Math.round((Math.min(done, total) / total) * 100)) : null

  if (msgEl) {
    if (texture) {
      msgEl.textContent = textureWarmLabel(getLanguage())
    } else if (hasDeterminate) {
      msgEl.textContent = state.shaderStats.compatibility ? t('Translating shaders in compatibility mode')
        : done >= total ? t('Finishing…') : t('Preparing shaders')
    } else if (!state.process.message || /^preparing shaders$/i.test(state.process.message.trim()) || /^starting/i.test(state.process.message.trim())) {
      msgEl.textContent = state.firstRunPending ? t('Scanning game shader archives…') : t('Scanning game shader archives (~1–2 min on first pass)…')
    } else {
      msgEl.textContent = backendText(state.process.message)
    }
  }

  if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '…'
  const eta = el('shader-eta')
  if (eta) {
    const elapsed = state.telemetry.startedAt ? Date.now() - state.telemetry.startedAt : 0
    eta.textContent = texture ? textureWarmLabel(getLanguage()) + (done == null ? '' : total != null && total > 0
      ? ' · ' + t('{0} / {1}', done.toLocaleString(getLanguage()), total.toLocaleString(getLanguage()))
      : ' · ' + done.toLocaleString(getLanguage()))
      : hasDeterminate && done > 0 && done < total && elapsed > 0
      ? t('About {0} left', formatDuration(Math.ceil(elapsed * (total - done) / done / 1000) * 1000))
      : hasDeterminate && done >= total ? t('Finishing…') : t('Estimating…')
  }
  if (track && fill) {
    track.setAttribute('aria-label', texture ? textureWarmLabel(getLanguage()) : t('Shader preparation progress'))
    if (pct == null) track.removeAttribute('aria-valuenow')
    else track.setAttribute('aria-valuenow', String(pct))
    track.classList.toggle('indeterminate', !hasDeterminate)
    fill.style.width = pct != null ? `${pct}%` : '34%'
  }

  if (cTrans) {
    cTrans.textContent =
      shaderDone != null && shaderTotal != null ? t('{0} / {1}', shaderDone.toLocaleString(getLanguage()), shaderTotal.toLocaleString(getLanguage())) : shaderDone != null ? shaderDone.toLocaleString(getLanguage()) : '—'
  }
  if (cCached) cCached.textContent = state.shaderStats.cached != null ? state.shaderStats.cached.toLocaleString(getLanguage()) : '—'
  if (cPipes) cPipes.textContent = state.shaderStats.pipelines != null ? state.shaderStats.pipelines.toLocaleString(getLanguage()) : '—'
  if (cElapsed) {
    cElapsed.textContent = state.telemetry.startedAt ? formatDuration(Date.now() - state.telemetry.startedAt) : '00:00'
  }
}

function isPlaying(): boolean {
  return !!state.process?.active && state.process.kind === 'play' && !ntcPhase(state.process)
}

function playHeading(): [string, string] {
  const phase = ntcPhase(state.process)
  if (phase && state.process?.message === 'NTC: repair') {
    return [phase, getLanguage() === 'ru'
      ? 'Лаунчер заново готовит текстуры на этом ПК. Восстановление можно отменить.'
      : 'The launcher is preparing textures again on this PC. You can cancel the repair.']
  }
  if (phase) return [phase, t('The game starts when preparation finishes.')]
  if (isPlaying()) return [t('Playing'), t('Changes here apply the next time you start the game. Press F10 in game to change settings now.')]
  if (showFirstRun()) return [t('Set up VODKA'), firstRunSubtitle()]
  if (state.process?.active && state.process.kind === 'shaders') {
    const heading = state.process.textureCacheV2?.phase === 'preparing' ? textureWarmLabel(getLanguage()) : t('Preparing shaders')
    return [heading, playWhenDone()
      ? t('The game starts when preparation finishes.')
      : state.process.textureCacheV2?.phase === 'preparing' ? '' : t('You can change settings while shaders are prepared.')]
  }
  if (state.process?.crash) {
    return [t('The game closed unexpectedly'), '']
  }
  const gpu = compactGpuName(state.hardware?.gpu)
  const vram = state.hardware?.vramBytes
  return [shadersReady() ? t('Ready to play') : t('Play'), vram ? t('{0} · {1} video memory', gpu, formatBytes(vram)) : gpu]
}

function renderFactsBarInner(): string {
  const { recommended, pending } = selectedRuntimes()
  const checked = state.runtimesChecked && !!recommended.length
  const problems = state.setupChecks.filter(check => check.status === 'bad' || check.status === 'warn').length
  const gameProblem = state.setupChecks.some(check => check.id === 'gamefiles' && check.status === 'bad')
  const preparing = state.process?.active && state.process.kind === 'shaders'
  const ready = shadersReady()
  const fact = (id: string, dot: string, label: string, action: string): string => `
    <button type="button" class="fact-item clickable" id="fact-${id}" ${action}>
      <span class="dot ${dot}"></span><span>${esc(label)}</span>
    </button>`
  return [
    fact('game', gameProblem ? 'warn' : 'ok', t('Game folder'), `data-jump-settings="game" data-focus-path="gameDir" title="${esc(state.config.paths.gameDir)}"`),
    fact('runtimes', !checked ? 'hollow' : pending.length ? 'warn' : 'ok',
      !checked ? t('Runtimes') : pending.length ? t('Runtimes · {0} pending', pending.length) : t('Runtimes verified'),
      'data-tab="Runtimes"'),
    fact('shaders', preparing ? 'live' : ready ? 'ok' : 'hollow',
      preparing ? t('Shaders · Preparing') : ready ? t('Shaders ready') : t('Shaders · Not checked'),
      preparing || ready ? 'data-tab="Logs"' : 'popovertarget="launch-menu"'),
    fact('pc', problems ? 'warn' : state.setupChecks.length ? 'ok' : 'hollow',
      state.setupChecks.length ? t('PC recommendations · {0}', problems) : t('Review PC recommendations'), 'data-tab="Setup"'),
  ].join('')
}

const lastFacts = new WeakMap<HTMLElement, string>()

function updateFactsBar(): void {
  const bar = el('play-facts')
  if (!bar) return
  bar.hidden = state.tab !== 'Play' || showFirstRun() || isPlaying()
  if (bar.hidden) return
  const html = renderFactsBarInner()
  if (lastFacts.get(bar) !== html) {
    replaceContent(bar, html)
    lastFacts.set(bar, html)
  }
}

function renderPresetRow(): { hint: string; control: string } {
  const presets = graphicsPresets()
  const current = presets.find(matchesPreset)
  const entry = current ?? presets[0]
  const buttons = presets.map(item => `
    <button type="button" class="seg-btn" role="radio" id="graphics-${item.id}" data-action="graphics-preset"
      data-profile="${item.id}" title="${esc(item.description)}" aria-checked="${item === current}"
      tabindex="${item === entry ? 0 : -1}"${state.hardwarePending ? ' disabled' : ''}>${tx(item.label)}</button>`).join('')
  return {
    hint: state.hardwarePending ? t('Detecting…') : current?.description ?? t('Custom mix'),
    control: `<div class="segmented" role="radiogroup" aria-label="${tx('Preset')}">${buttons}</div>`,
  }
}

function generatorSelect(disabled: boolean): string {
  const options = segmentedTitleControls.frame_generator.filter(option => option.value !== 'dlss' || isNvidiaGpu())
  const current = settingValue('frame_generator')
  return `<div class="select-wrap generator-select">
    <select class="select-native" id="quick-generator" aria-label="${tx('Frame generator')}" data-setting="frame_generator"${disabled ? ' disabled' : ''}>
      ${options.map(option => `<option value="${esc(option.value)}"${current === option.value ? ' selected' : ''}>${tx(option.label)}</option>`).join('')}
    </select><span class="select-chevron">${icons.chevron}</span>
  </div>`
}

function renderQuickGraphicsInner(): string {
  const up = settingValue('upscaler')
  const fg = settingValue('frame_generation')
  const gen = settingValue('frame_generator')
  const generatorDisabled = getFieldDimState('frame_generator').disabled
  const preset = renderPresetRow()
  const pins = state.config.linux?.pins
  const pinned = t('Pinned in Settings → Game & Launcher')
  const overrides = presetOverrides().length
    ? `<button type="button" class="link-btn" data-jump-settings="game" data-show-overrides>${tx('Launch overrides')}</button>` : ''
  const wantsXessFg = !generatorDisabled && gen === 'xess'
  // Launcher writes are loaded on startup. Only the in-game F10 menu
  // queues changes in the running process, even for When::Now settings.
  const row = (label: string, hint: string, control: string, note = ''): string => `
    <div class="quick-item">
      <div class="quick-copy">
        <span class="quick-label">${esc(label)}</span>
        ${hint ? `<small class="quick-hint">${esc(hint)}</small>` : ''}
      </div>
      <div class="quick-pair">${control}</div>
      ${note}
    </div>`
  return `${renderFitHint()}<div class="quick-grid">
    ${row(t('Preset'), preset.hint, preset.control, overrides)}
    ${row(t('Console profile'), t('Series S uses less video memory. Series X shows more detail.'),
      renderSegmentedHtml('option', 'console', state.config.launch.console, [
        { value: 'series-s', label: 'Series S' }, { value: 'series-x', label: 'Series X' },
      ]))}
    ${row(t('Resolution'), '', renderResolutionSelectHtml('quick-resolution'))}
    ${row(t('Upscaler'), pins?.upscaler || pins?.upscaler_mode ? pinned : displayChoice('upscaler_mode') !== settingValue('upscaler_mode') && up !== 'off'
      ? t('DLAA is unavailable with these settings. Using Quality.') : '',
      renderSegmentedHtml('setting', 'upscaler', up, segmentedTitleControls.upscaler) +
        renderUpscalerModeSelectHtml('quick-upscaler-mode', up === 'off'),
      up === 'xess' && !wantsXessFg ? runtimeNote('xess') : '')}
    ${row(t('Frame generation'), pins?.frame_generation ? pinned : '',
      renderSegmentedHtml('setting', 'frame_generation', fg, frameGenerationOptions()) + generatorSelect(generatorDisabled),
      wantsXessFg ? runtimeNote('xess') : runtimeNote('dlss'))}
    ${row(t('FPS cap'), pins?.frame_rate ? pinned : '', renderSegmentedHtml('setting', 'frame_rate', settingValue('frame_rate'), segmentedTitleControls.frame_rate))}
  </div>`
}

function updateQuickGraphics(): void {
  const host = el('quick-graphics-body')
  if (host) replaceContent(host, renderQuickGraphicsInner())
  views.updateChrome()
}

interface NtcCoverage {
  version: 1
  covered: number
  total: number
  complete: number
  archives: number
  uncompressed_captures?: number
  packed_captures?: number
}

function renderNtcCoverage(data: NtcCoverage | null): string {
  const language = getLanguage()
  const ru = language === 'ru'
  const title = ru ? 'Сбор текстур NTC' : 'NTC texture collection'
  if (!data) {
    return `<strong>${title}</strong><span class="ntc-note">${ru ? 'Ожидание данных об архивах игры…' : 'Waiting for game archive data…'}</span>`
  }

  const { covered, total, complete } = data
  const fmt = new Intl.NumberFormat(language)
  const pct = Math.floor(10000 * covered / total) / 100
  const share = pct.toLocaleString(language, { minimumFractionDigits: 2, maximumFractionDigits: 2 })
  const { uncompressed_captures: uncompressed, packed_captures: packed } = data
  const packStats = uncompressed == null || packed == null ? '' : `
    <div class="ntc-summary">
      <span>${ru ? 'Образцы без NTC' : 'Uncompressed captures'} <strong>${fmt.format(uncompressed)}</strong></span>
      <span>${ru ? 'Готовые NTC-блоки' : 'Packed NTC blocks'} <strong>${fmt.format(packed)}</strong></span>
    </div>`
  const note = ru
    ? 'Учитывается хотя бы один блок текстуры. Сжатие в NTC считается отдельно.'
    : 'A texture counts once at least one block is collected. Compression is tracked separately.'
  return `
    <div class="ntc-summary">
      <strong>${title}</strong><span>${fmt.format(covered)} / ${fmt.format(total)}</span>
      <b>${share}%</b>
    </div>
    <div class="ntc-track" role="progressbar" aria-label="${title}" aria-valuenow="${covered}" aria-valuemin="0" aria-valuemax="${total}">
      <div style="width:${pct}%"></div>
    </div>
    <div class="ntc-summary">
      <span>${ru ? 'Ещё не встречались' : 'Textures not yet seen'} <strong>${fmt.format(total - covered)}</strong></span>
      <span>${ru ? 'Текстуры со всеми блоками' : 'Textures with all blocks collected'} <strong>${fmt.format(complete)}</strong></span>
    </div>
    ${packStats}<span class="ntc-note">${note}</span>`
}

async function refreshNtcCoverage(): Promise<void> {
  const card = el('ntc-coverage')
  if (!card || card.dataset.busy) return
  const larpExe = state.config.paths.larpExe
  card.dataset.busy = '1'
  try {
    const data = await invoke<NtcCoverage | null>('ntc_coverage', { larpExe }).catch(() => null)
    if (card !== el('ntc-coverage') || larpExe !== state.config.paths.larpExe) return
    const id = [getLanguage(), data?.covered, data?.total, data?.complete, data?.uncompressed_captures, data?.packed_captures].join('/')
    if (id !== card.dataset.snapshot) {
      card.innerHTML = renderNtcCoverage(data)
      card.dataset.snapshot = id
    }
  } finally {
    delete card.dataset.busy
  }
}

function renderPlay(): string {
  const setup = showFirstRun()
  const ntc = state.config.launch.ntcMode
  const coverage = !setup && (ntc === 'collect' || ntc === 'on') && 'ntcHud' in state.boot.defaultLaunch
  // Prepare can run before the data folder is ready for Play.
  return `
    <div class="play-stack">
      <section id="crash-card" tabindex="-1" aria-labelledby="crash-title" hidden></section>
      ${setup ? renderFirstRunSetup() : ''}
      <div class="update-banner" id="update-banner" role="region" aria-label="${tx('VODKA update')}" hidden></div>
      <div class="callout" id="shader-result" hidden>
        <p class="callout-text" id="shader-result-text" role="status"></p>
        <p class="callout-text" id="texture-warm-result" role="status" hidden></p>
        <button type="button" class="btn sm ghost" data-action="dismiss-shader-result">${tx('Dismiss')}</button>
      </div>
      <div class="shader-drawer" id="shader-drawer" aria-label="${tx('Shader preparation')}" hidden>
        <div class="shader-drawer-top">
          <div class="shader-drawer-title">
            <span class="shader-drawer-msg" id="shader-msg">${tx('Starting…')}</span>
          </div>
        </div>
        <p class="callout-text" id="shader-compile-limit" role="status" hidden></p>
        <dl class="shader-counters">
          <div class="shader-counter"><dt id="shader-counter-label">${tx('Processed')}</dt><dd id="shader-c-translated">—</dd></div>
          <div class="shader-counter"><dt>${tx('Cached')}</dt><dd id="shader-c-cached">—</dd></div>
          <div class="shader-counter"><dt>${tx('Pipelines')}</dt><dd id="shader-c-pipelines">—</dd></div>
          <div class="shader-counter"><dt>${tx('Elapsed')}</dt><dd id="shader-c-elapsed">00:00</dd></div>
        </dl>
      </div>

      ${coverage ? `<section class="ntc-coverage">
        <div id="ntc-coverage">${renderNtcCoverage(null)}</div>
        <div class="ntc-actions">
          <button type="button" class="ntc-reference" data-action="reveal-ntc-reference">
            ${icons.folder}${getLanguage() === 'ru' ? 'Показать' : 'Show'} reference-v1.ntci
          </button>
          ${compressTexturesButton()}
        </div>
        <span class="ntc-note" id="ntc-reference-status" role="status"></span>
        ${compressTexturesNotice()}
      </section>` : ''}

      <section class="quick-card" aria-label="${tx('Settings profile')}">
        <div class="section-head">
          <label class="section-title" for="play-profile">${tx('Settings profile')}</label>
          <button type="button" class="link-btn" data-action="manage-profiles">${tx('Manage profiles')}${icons.arrowRight}</button>
        </div>
        <div class="quick-item">
          <small class="quick-copy quick-hint">${tx('Choose the settings to use next time you play.')}</small>
          <div class="quick-pair">${renderProfileSelect('play-profile')}</div>
        </div>
      </section>

      ${!setup ? `<section class="quick-card" aria-label="${tx('Quick graphics settings')}">
        <div class="section-head">
          <h2 class="section-title">${tx('Graphics')}</h2>
          <span id="settings-sync-pill" class="sync-pill" role="status" hidden></span>
          <button type="button" class="link-btn" data-jump-settings="graphics">
            <span>${tx('All settings')}</span>${icons.arrowRight}
          </button>
        </div>
        <div id="quick-graphics-body">${renderQuickGraphicsInner()}</div>
      </section>` : ''}
    </div>`
}

const playPage: Page = {
  render: renderPlay, restoreFocus: true,
  mounted() { void refreshNtcCoverage() },
  update() {
    if (showFirstRun()) updateFirstRunActions()
    updateFactsBar()
    const quick = el('quick-graphics-body')
    if (quick) quick.classList.toggle('playing', isPlaying())
    if (!state.process?.active || state.process.kind !== 'shaders') updateShaderDrawer()
  },
}

export {
  ingestLogMetrics,
  playPage,
  refreshNtcCoverage,
  resetLiveMetrics,
  updateFactsBar,
  playHeading,
  updateQuickGraphics,
  updateShaderDrawer,
}

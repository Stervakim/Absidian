import { getLanguage } from './i18n'
import { state } from './state'
import type { ProcessStatus, TextureCacheWarmStatus } from './types'

function ntcPhase(status: ProcessStatus | undefined): string {
  if (!status?.active || status.kind !== 'play') return ''
  const ru = getLanguage() === 'ru'
  switch (status.message) {
    case 'NTC: index': return ru ? 'Индексация текстур NTC' : 'Indexing NTC textures'
    case 'NTC: prepare': return ru ? 'Сжатие текстур NTC' : 'Compressing NTC textures'
    case 'NTC: repair': return ru ? 'Восстановление текстур NTC' : 'Repairing NTC textures'
    case 'NTC: waiting': return ru ? 'Ожидание подготовки NTC' : 'Waiting for NTC preparation'
    case 'NTC: verify': return ru ? 'Проверка текстур NTC' : 'Verifying NTC textures'
    default: return ''
  }
}

// The backend validates folders, but does not inspect a cache at startup.
// Only a completed, non-legacy run for these inputs can establish readiness.
function preparationPaths(): string {
  const { gameDir, larpExe, dataDir, cacheDir, shaderReplace } = state.config.paths
  return JSON.stringify([gameDir, larpExe, dataDir, cacheDir, shaderReplace,
    ...(state.config.launch?.textureCacheV2 ? ['texture-cache-v2', state.config.paths.textureCacheV2Dir ?? ''] : [])])
}

function preparationInputs(): string {
  const effects = ['depth_of_field', 'vignette', 'aim_vignette', 'dark_edges', 'heat_haze']
  return JSON.stringify([preparationPaths(), state.config.launch.prepareMode,
    !!state.config.launch.graphics017, ...effects.map(key => state.values[key])])
}

let activeInputs: { paths: string; settings: string; warmV2: boolean } | undefined
let preparedInputs: string | undefined
let launchAfter = false

function shadersReady(): boolean {
  return !!preparedInputs && preparedInputs === preparationInputs()
}

function playWhenDone(): boolean {
  return launchAfter
}

function setPlayWhenDone(value: boolean): void {
  launchAfter = value
}

function beginPreparation(): void {
  activeInputs = { paths: preparationPaths(), settings: preparationInputs(), warmV2: !!state.config.launch?.textureCacheV2 }
  preparedInputs = undefined
}

function preparationTextureResult(status: ProcessStatus): TextureCacheWarmStatus | undefined {
  if (status.kind !== 'shaders' || status.active) return
  const reported = status.textureCacheV2
  if (reported && reported.phase !== 'preparing') return reported
  if (!(activeInputs?.warmV2 ?? state.config.launch?.textureCacheV2)) return
  return { phase: 'unavailable', reason: status.cancelled ? 'cancelled' : status.failed ? 'shader_failed' : 'unreported' }
}

function textureWarmLabel(lang: string): string {
  return lang === 'ru' ? 'Подготовка кэша текстур v2' : 'Preparing Texture Cache v2'
}

function textureWarmResult(status: TextureCacheWarmStatus, lang: string): string {
  const ru = lang === 'ru'
  if (status.reason === 'cancelled') return ru ? 'Подготовка кэша текстур v2 отменена.' : 'Texture Cache v2 preparation cancelled.'
  if (status.reason === 'invalid-parent') return ru ? 'Папка кэша текстур v2 недоступна. Проверьте её в настройках.' : 'The Texture Cache v2 folder is unavailable. Check it in Settings.'
  if (status.phase === 'error') return ru ? 'Не удалось подготовить кэш текстур v2. Подробности в журналах.' : 'Texture Cache v2 preparation failed. See the logs.'
  if (status.phase === 'unavailable') {
    if (status.reason === 'shader_failed' || status.reason === 'shaders-not-prepared') return ru ? 'Кэш текстур v2 не подготовлен: подготовка шейдеров не завершилась.' : 'Texture Cache v2 was not prepared because shader preparation did not finish.'
    if (status.reason === 'unreported' || status.reason === 'no-proof') return ru ? 'Подготовка кэша текстур v2 не подтверждена.' : 'Texture Cache v2 preparation was not confirmed.'
    return ru ? 'Подготовка кэша текстур v2 недоступна для этого запуска.' : 'Texture Cache v2 preparation was unavailable for this run.'
  }
  if (status.phase === 'preparing') return textureWarmLabel(lang)
  const fmt = new Intl.NumberFormat(lang)
  const count = (value: number | null | undefined) => value == null ? '—' : fmt.format(value)
  return ru
    ? `Кэш текстур v2 · Записано: ${count(status.prepared)}, уже в кэше: ${count(status.reused)}, пропущено: ${count(status.skipped)}.`
    : `Texture Cache v2 · Written: ${count(status.prepared)}, reused: ${count(status.reused)}, skipped: ${count(status.skipped)}.`
}

// Consume the one-shot request even on cancellation, failure or a path change.
function finishPreparation(): boolean {
  const inputs = activeInputs
  activeInputs = undefined
  const requested = launchAfter
  launchAfter = false
  const status = state.process
  if (!inputs || !status || status.active || status.kind !== 'shaders' || status.cancelled ||
      status.failed || state.stopping || state.shaderStats.compatibility ||
      status.message === 'Shader translation finished in compatibility mode') return false
  const { done, total } = state.shaderStats
  if (total != null && (!total || done == null || done < total)) return false
  if (inputs.paths !== preparationPaths()) return false
  if (inputs.warmV2 && status.textureCacheV2?.phase !== 'complete') return false
  if (state.shaderStats.newlyTranslated != null) preparedInputs = inputs.settings
  return requested && state.ready && !state.cacheWrite && (!state.cacheEdit || state.cacheEdit.value === state.config.paths.cacheDir)
}

export { ntcPhase, beginPreparation, finishPreparation, playWhenDone, setPlayWhenDone, shadersReady, preparationTextureResult, textureWarmLabel, textureWarmResult }

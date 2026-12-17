import { invoke } from '@tauri-apps/api/core'
import { getLanguage } from './i18n'
import { esc } from './ui'

type CompressionStatus = {
  toolPath: string | null
  phase: 'idle' | 'running' | 'complete' | 'error'
  completed?: number
  total?: number
  packed?: number
  rejected?: number
  indexExported?: boolean
  errorCode?: string
}

type CompressionActions = {
  status: () => Promise<CompressionStatus>
  choose: () => Promise<CompressionStatus | null>
  start: () => Promise<CompressionStatus>
  show: (status: CompressionStatus) => void
}

export async function beginNtcCompression(actions: CompressionActions): Promise<void> {
  const status = await actions.status()
  if (status.phase === 'running') {
    actions.show(status)
    return
  }
  if (!status.toolPath || status.errorCode === 'invalid_tool' || status.errorCode === 'missing_tool') {
    const selected = await actions.choose()
    if (!selected) return
    actions.show(selected.toolPath || selected.phase === 'error'
      ? selected
      : { ...selected, phase: 'error', errorCode: 'missing_tool' })
    return
  }
  actions.show(await actions.start())
}

const copy = (en: string, ru: string) => getLanguage() === 'ru' ? ru : en
const label = () => copy('Compress textures', 'Сжать текстуры')
let latest: CompressionStatus | undefined
let pending = false
let poll: ReturnType<typeof setTimeout> | undefined

function describe(status: CompressionStatus | undefined): string {
  if (!status) return ''
  if (status.phase === 'idle') return status.toolPath
    ? copy('Compressor selected. Click Compress textures again to start.', 'Утилита выбрана. Нажмите «Сжать текстуры» ещё раз, чтобы начать.')
    : ''
  if (status.phase === 'running') {
    const attempts = status.completed == null ? '' : status.total ? `${status.completed}/${status.total}` : String(status.completed)
    const detail = attempts ? copy(` Attempts: ${attempts}.`, ` Попыток: ${attempts}.`) : ''
    return copy('Compressing textures…', 'Сжимаем текстуры…') + detail
  }
  if (status.phase === 'complete') {
    const detail = status.packed != null && status.rejected != null
      ? copy(` Packed: ${status.packed}. Rejected: ${status.rejected}.`, ` Сжато: ${status.packed}. Отклонено: ${status.rejected}.`)
      : status.completed == null ? '' : copy(` Attempts: ${status.completed}.`, ` Попыток: ${status.completed}.`)
    const index = status.indexExported === true
      ? copy(' reference-v1.ntci updated.', ' Индекс reference-v1.ntci обновлён.')
      : status.indexExported === false
        ? copy(' Could not update reference-v1.ntci.', ' Не удалось обновить индекс reference-v1.ntci.')
        : ''
    return copy('Texture compression finished.', 'Сжатие текстур завершено.') + detail + index
  }
  switch (status.errorCode) {
    case 'missing_tool':
      return copy('Choose the NVIDIA NTC compression tool to continue.', 'Выберите утилиту сжатия NVIDIA NTC, чтобы продолжить.')
    case 'invalid_tool':
      return copy('That file is not a supported NVIDIA NTC compression tool. Choose a different executable.', 'Этот файл не подходит для сжатия NVIDIA NTC. Выберите другой EXE-файл.')
    case 'no_inputs':
      return copy('No textures to compress. Collect textures first.', 'Нет текстур для сжатия. Сначала соберите текстуры.')
    case 'busy':
      return copy('Close the game or wait for the current task to finish, then try again.', 'Выйдите из игры или дождитесь окончания текущей задачи, затем повторите попытку.')
    case 'missing_python':
      return copy('Python is required to compress captured textures.', 'Для сжатия собранных текстур нужен Python.')
    case 'unsupported_platform':
      return copy('Texture compression is available on Windows only.', 'Сжатие текстур доступно только в Windows.')
    case 'status_failed':
      return copy('Could not check compression progress. Click again to check the current status.', 'Не удалось проверить ход сжатия. Нажмите ещё раз, чтобы узнать текущий статус.')
    default:
      return copy('Texture compression failed. Check the launcher logs for details.', 'Не удалось сжать текстуры. Подробности в журналах лаунчера.')
  }
}

export function compressTexturesButton(): string {
  return `<button type="button" class="ntc-reference" id="ntc-compress-button" data-action="compress-ntc-textures"${pending || latest?.phase === 'running' ? ' disabled' : ''}>${esc(label())}</button>`
}

export function compressTexturesNotice(): string {
  return `<span class="ntc-note" id="ntc-compress-status" role="status">${esc(describe(latest))}</span>`
}

function refreshNotice(): void {
  const button = document.getElementById('ntc-compress-button') as HTMLButtonElement | null
  const notice = document.getElementById('ntc-compress-status')
  if (button) button.disabled = pending || latest?.phase === 'running'
  if (notice) {
    const text = describe(latest)
    if (notice.textContent !== text) notice.textContent = text
  }
}

function show(status: CompressionStatus, onComplete: () => void): void {
  const completed = status.phase === 'complete' && latest?.phase !== 'complete'
  latest = status
  refreshNotice()
  if (completed) onComplete()
  if (status.phase === 'running' && poll === undefined) {
    poll = setTimeout(async () => {
      poll = undefined
      try {
        show(await invoke<CompressionStatus>('ntc_compress_status'), onComplete)
      } catch {
        show({ toolPath: status.toolPath, phase: 'error', errorCode: 'status_failed' }, onComplete)
      }
    }, 1000)
  }
}

export async function runNtcCompression(onComplete: () => void): Promise<void> {
  if (pending || latest?.phase === 'running') return
  pending = true
  refreshNotice()
  try {
    await beginNtcCompression({
      status: () => invoke<CompressionStatus>('ntc_compress_status'),
      choose: () => invoke<CompressionStatus | null>('ntc_choose_compressor'),
      start: () => invoke<CompressionStatus>('ntc_start_compression'),
      show: status => show(status, onComplete),
    })
  } catch (error) {
    show({ toolPath: latest?.toolPath ?? null, phase: 'error', errorCode: String(error) }, onComplete)
  } finally {
    pending = false
    refreshNotice()
  }
}

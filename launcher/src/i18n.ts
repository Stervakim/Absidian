import type { Language } from './types'

export const LAUNCHER_LANGUAGES: readonly [Language, string][] = [
  ['auto', 'Follow system language'],
  ['en', 'English'],
  ['ar', 'العربية'],
  ['zh-CN', '简体中文'],
  ['zh-TW', '繁體中文'],
  ['es', 'Español'],
  ['pt-BR', 'Português (Brasil)'],
  ['fr', 'Français'],
  ['de', 'Deutsch'],
  ['ru', 'Русский'],
  ['it', 'Italiano'],
  ['pl', 'Polski'],
  ['tr', 'Türkçe'],
  ['ja', '日本語'],
  ['ko', '한국어'],
]

type Locale = Exclude<Language, 'auto'>
type Messages = Readonly<Record<string, string>>

// Only launcher copy is branded. Keep technical names, paths, logs and user data intact.
const absidianLabels = [
  "Check the VODKA core in Settings → Folders.",
  "That is the launcher itself. Check the VODKA core in Settings → Folders.",
  "Balanced requires a newer VODKA core. Update or choose Fast or Full.",
  "Check the VODKA core in Settings → Folders first.",
  "Check the game folder and VODKA core in Settings → Folders.",
  "Choose the VODKA core in Settings → Folders first.",
  "Download the compiler from Microsoft, verify both checksums and install it beside the VODKA core?",
  "Path to the VODKA core",
  "The shader-replace folder has no VODKA shader files. Extract shader-replace again from the complete release archive.",
  "VODKA will verify the download against the SHA-256 checksum from {0}.",
  "Check for a VODKA update and try again.",
  "VODKA could not read the executable image.",
  "VODKA could not recognize this game build.",
  "VODKA stopped on an internal error.",
  "VODKA backs up your saves before every import or update.",
  "VODKA finds most things on its own.",
  "VODKA core found",
  "VODKA core",
  "Choose the VODKA core from your installation.",
  "Choose a save folder separate from the current VODKA saves.",
  " Your previous VODKA saves were kept in {0}.",
  "Applies to the VODKA launcher and all in-game overlays (F9 performance HUD, F10 menu, pipeline progress). Default: Ember.",
  "Bring your story saves over. Your current VODKA saves are backed up first, never deleted.",
  "Changes the language of the VODKA launcher interface.",
  "Clean ({0} VODKA shader files, no foreign shader packs).",
  "Could not determine VODKA install directory",
  "VODKA could not initialize Direct3D 12 ({0}). See launcher.log for details.",
  "VODKA could not resolve the import {0} (0xC0000409). See launcher.log for details.",
  "VODKA requires Direct3D 12 enhanced barriers, which are unavailable on the selected GPU (0x887A0004).",
  "Downloading VODKA v{0}…",
  "Found {0} unrecognized extra file(s) in shader-replace. Clean them so only VODKA's shipped shaders remain.",
  "Installing VODKA v{0}…",
  "None running. If buttons still feel swapped, turn off Steam Input for VODKA (when added to Steam) and the controller's own remap app (e.g. SCUF).",
  "Set up <b>VODKA</b>",
  "Set up VODKA",
  "VODKA version",
  "Install VODKA v{0}?",
  "This replaces VODKA and its launcher. Your game and saves stay in place. Older versions may ignore newer settings.",
  "Stop VODKA before installing an update",
  "Stop VODKA before installing an update.",
  "Updated to v{0} — restarting VODKA…",
  "VODKA update",
  'This VODKA installation is already in use. Close the other game or wait for the update to finish.',
  'Cannot lock the VODKA installation. Network shares may require write access to the lock file.',
  'Another VODKA installation is already open. Close it before using this shortcut.',
  "VODKA v{0} is available",
  "VODKA v{0} is available — click to install",
  "VODKA v{0} is up to date.",
  "VODKA v{0} · Quick settings save automatically and apply when the game starts.",
  "{0} running: it can swap triggers and bumpers or send each button twice. Close it while playing (VODKA reads Xbox, PlayStation and most pads directly).",
  "VODKA {0} is available",
  "No matching bundled vodka.exe found.",
  "Use bundled vodka.exe",
  "The selected vodka.exe is from an older release that does not support --console. Choose the bundled vodka.exe in Settings → Launcher → Folders → VODKA core.",
  "Incomplete bundled shader pack ({0} missing) in {1}. Restore the matching pack or select the new vodka.exe in Settings → Launcher → Folders → VODKA core. Missing files: {2}",
  "How many shaders VODKA compiles before the game starts. Full prevents the most stutter. Fast starts sooner but stutters more.",
  "Writes VODKA’s recommended shader settings to the NVIDIA driver. Windows asks for administrator approval.",
  "Check the VODKA core in Settings → Launcher → Folders.",
  "That is the launcher itself. Check the VODKA core in Settings → Launcher → Folders.",
  "Check the VODKA core in Settings → Launcher → Folders first.",
  "Check the game folder and VODKA core in Settings → Launcher → Folders.",
  "Choose the VODKA core in Settings → Launcher → Folders first.",
  "Choose a folder outside the VODKA source tree",
  "Downloaded release archive contained no VODKA files",
  "Missing shader-replace folder next to vodka.exe. Extract the full vodka-win64.zip archive (including shader-replace) into one folder.",
  "Stop the current VODKA operation before installing runtimes",
  "The VODKA executable needs a parent directory",
  "What generates the pictures between the title's frames: NVIDIA DLSS frame generation (Streamline; RTX 40/50 or MFG-Unlocker), AMD FSR (2x on any card), or Intel XeSS (2x on NVIDIA/AMD, 2x-4x on Intel Arc; libxess_fg.dll + libxell.dll in xess\\ beside vodka.exe; takes effect on restart).",
  "{0}. VODKA is tuned and tested on NVIDIA only.",
  "{0}. VODKA is tuned and tested on NVIDIA only; AMD cards often crash in the shader compiler. LarpCity has a separate AMD build.",
  "{0} reports DXR tier {1} to VODKA. Its lighting needs tier 1.1.",
  "{0} reports no DXR support to VODKA. Its lighting needs tier 1.1.",
  "This puts back the exact pagefile settings VODKA saved before its change.",
  "On (set by VODKA)",
  "VODKA changes one NVIDIA driver setting, for {0} only. Other games and your global NVIDIA settings stay as they are.",
  "The setting was changed outside VODKA, so nothing was changed. Check it by hand.",
  "An earlier VODKA change is still in place. Restore it first.",
  "Set up in a way VODKA does not change automatically. Check it in the Windows Virtual memory settings.",
  "Turned off in VODKA's launch settings, so lighting is simplified.",
  "There is no VODKA pagefile change to restore. Recheck to refresh.",
  "There is no VODKA DXR change to restore. Recheck to refresh.",
  "Select a VODKA core (vodka.exe) from a VODKA release first.",
  "No drive has enough free space for VODKA to add a pagefile safely (about 30 GB). Free up space and press Recheck all, or set it by hand:",
  "In Windows Settings, open System, Display, Graphics and set vodka.exe to High performance.",
  "Restart VODKA and press Recheck all.",
  "VODKA only changes this itself when vodka.exe has an NVIDIA profile of its own. To change it by hand:",
  "Open NVIDIA Profile Inspector and select the profile that contains vodka.exe.",
  "Close VODKA completely, start it again and press Recheck all.",
] as const

const absidianEngineCopy = {
  'GPU used by vodka.exe': ['GPU used by the Absidian engine', 'Видеокарта ядра Absidian'],
  'vodka.exe now runs on the High performance GPU.': ['The Absidian engine now uses the high-performance GPU.', 'Ядро Absidian теперь использует высокопроизводительную видеокарту.'],
  "The driver's shader heap is raised for vodka.exe (fewer 0x887A0005 device resets).": ['The driver allocates more shader memory for the Absidian engine (fewer 0x887A0005 device resets).', 'Драйвер выделяет больше памяти для шейдеров ядра Absidian (меньше сбоев с кодом 0x887A0005).'],
  'Starting vodka.exe': ['Starting the Absidian engine', 'Запуск ядра Absidian'],
  'Stopping vodka.exe': ['Stopping the Absidian engine', 'Остановка ядра Absidian'],
  'Select the VODKA executable (vodka.exe)': ['Select the Absidian engine executable', 'Выберите исполняемый файл ядра Absidian'],
  'Two steps: point VODKA at the game and at vodka.exe. Everything else is set up for you.': ['Select the game location and the Absidian engine. The launcher handles the rest.', 'Укажите расположение игры и ядра Absidian. Остальное настроит лаунчер.'],
  'Applies NVIDIA driver profile tweaks via <code>vodka nvprofile</code> (may ask for admin rights).': ['Applies NVIDIA driver profile tweaks (may ask for admin rights).', 'Настраивает профиль драйвера NVIDIA (могут потребоваться права администратора).'],
  'Shortcut "VODKA" created on the desktop': ['Launcher shortcut created on the desktop', 'Ярлык лаунчера создан на рабочем столе'],
  'Shortcut "VODKA" updated on the desktop': ['Launcher shortcut updated on the desktop', 'Ярлык лаунчера обновлён на рабочем столе'],
} as const

// Load only the language the player needs.
const catalogs: Record<Locale, () => Promise<Messages>> = {
  en: async () => ({}),
  'ar': async () => (await import('./locales/ar')).default,
  'zh-CN': async () => (await import('./locales/zh-CN')).default,
  'zh-TW': async () => (await import('./locales/zh-TW')).default,
  'es': async () => (await import('./locales/es')).default,
  'pt-BR': async () => (await import('./locales/pt-BR')).default,
  'fr': async () => (await import('./locales/fr')).default,
  'de': async () => (await import('./locales/de')).default,
  'ru': async () => (await import('./locales/ru')).default,
  'it': async () => (await import('./locales/it')).default,
  'pl': async () => (await import('./locales/pl')).default,
  'tr': async () => (await import('./locales/tr')).default,
  'ja': async () => (await import('./locales/ja')).default,
  'ko': async () => (await import('./locales/ko')).default,
}

let language: Locale = 'en'
let messages: Messages = {}
let request = 0

export function systemLocale(tags: readonly string[]): Locale {
  for (const tag of tags) {
    try {
      const locale = new Intl.Locale(tag.replaceAll('_', '-'))
      const code = locale.language
      if (code === 'zh') return locale.maximize().script === 'Hant' ? 'zh-TW' : 'zh-CN'
      if (code === 'pt') return 'pt-BR'
      if (Object.hasOwn(catalogs, code)) return code as Locale
    } catch {
      // Ignore malformed OS language tags.
    }
  }
  return 'en'
}

/** Keep the saved preference separate from the language currently displayed. */
export async function setLanguage(value: string, system: string | null): Promise<Language | null> {
  const serial = ++request
  const preference = Object.hasOwn(catalogs, value) ? value as Locale : 'auto'
  const next = preference === 'auto' ? systemLocale(system ? [system] : navigator.languages) : preference
  const table = await catalogs[next]()
  if (serial !== request) return null
  if (document.documentElement.dataset?.brand === 'absidian') {
    const branded = { ...table }
    // Substitute launcher's own strings before interpolating user paths and diagnostics.
    for (const key of [...absidianLabels, ...Object.keys(absidianEngineCopy)]) {
      branded[key] = (table[key] ?? key)
        .replaceAll('VODKA core', 'Absidian engine').replaceAll('VODKA', 'Absidian')
        .replaceAll('vodka.exe', 'Absidian.exe').replaceAll('vodka-win64.zip', 'absidian-win64.zip')
    }
    for (const [key, [en, ru]] of Object.entries(absidianEngineCopy)) {
      if (next === 'ru' || next === 'en' || !table[key]) branded[key] = next === 'ru' ? ru : en
    }
    messages = branded
  } else {
    messages = table
  }
  language = next
  document.documentElement.lang = next
  document.documentElement.dir = next === 'ar' ? 'rtl' : 'ltr'
  return preference
}

export function getLanguage(): Locale {
  return language
}

/** Joins short facts in one line, such as a date and a slot count. */
export function listSeparator(): string {
  const language = getLanguage()
  return language === 'ar' ? '، ' : /^(zh|ja)/.test(language) ? '、' : ', '
}

export function t(source: string, ...args: (string | number)[]): string {
  const text = Object.hasOwn(messages, source) ? messages[source] : source
  if (!args.length) return text
  // Keep the two operands together in an RTL sentence. The inner isolates
  // still protect each operand (including Arabic digits and localized units).
  const template = language === 'ar'
    ? text.replace(/\{\d+\}\s*[/-]\s*\{\d+\}/g, '\u2066$&\u2069')
    : text
  const formatted = template.replace(/\{(\d+)\}/g, (key, index) => {
    const value = args[Number(index)]
    if (value == null) return key
    // Keep paths, hardware names and dimensions readable inside Arabic sentences.
    return language === 'ar' && value !== '' ? '\u2068' + value + '\u2069' : String(value)
  })
  // Runtime downloads also join two separately formatted sizes with a slash.
  // Keep each value with its unit and the separator between two LTR runs.
  if (language === 'ar' && /^\{0\} (?:[KMG]i?)?B$/.test(source)) return '\u200e\u2066' + formatted + '\u2069\u200e'
  return formatted
}

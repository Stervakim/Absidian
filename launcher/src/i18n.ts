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
  'Set up VODKA',
  'VODKA finds most things on its own.',
  'VODKA backs up your saves before every import or update.',
  'VODKA version',
  'VODKA update',
  'VODKA {0} is available',
  'VODKA will verify the download against the SHA-256 checksum from {0}.',
  'Stop VODKA before installing an update.',
  'Downloading VODKA v{0}…',
  'Installing VODKA v{0}…',
  'Updated to v{0} — restarting VODKA…',
  'VODKA core',
  'VODKA core found',
  'Path to the VODKA core',
  'Choose the VODKA core from your installation.',
  'Check the VODKA core in Settings → Folders first.',
  'Check the game folder and VODKA core in Settings → Folders.',
] as const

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
    for (const key of absidianLabels) branded[key] = (table[key] ?? key).replaceAll('VODKA', 'Absidian')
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

export function t(source: string, ...args: (string | number)[]): string {
  const text = Object.hasOwn(messages, source) ? messages[source] : source
  if (!args.length) return text
  // Keep the two operands together in an RTL sentence. The inner isolates
  // still protect each operand (including Arabic digits and localized units).
  const template = language === 'ar'
    ? text.replace(/\{\d+\}\s*\/\s*\{\d+\}/g, '\u2066$&\u2069')
    : text
  const formatted = template.replace(/\{(\d+)\}/g, (key, index) => {
    const value = args[Number(index)]
    if (value == null) return key
    // Keep paths, hardware names and dimensions readable inside Arabic sentences.
    return language === 'ar' && value !== '' ? '\u2068' + value + '\u2069' : String(value)
  })
  // Runtime downloads also join two separately formatted sizes with a slash.
  // Keep each value with its unit and the separator between two LTR runs.
  if (language === 'ar' && /^\{0\} (?:[KMG]i)?B$/.test(source)) return '\u200e\u2066' + formatted + '\u2069\u200e'
  return formatted
}

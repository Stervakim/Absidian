// Aggregate before the visible log buffer can roll over. Store only numeric
// metrics, never log lines, paths or game data.
const key = 'absidian.last-session.v1'

interface Summary {
  duration: number
  fps: number | null
  prep: number | null
  hitches: number
  longest: number | null
  send: number | null
  samples: number
}

function restore(): Summary | undefined {
  try {
    const s = JSON.parse(localStorage.getItem(key) ?? 'null')
    const valid = (v: unknown) => typeof v === 'number' && Number.isFinite(v) && v >= 0
    if (s && [s.duration, s.hitches, s.samples].every(valid)
      && [s.fps, s.prep, s.longest, s.send].every(v => v === null || valid(v))) return s
  } catch { /* Storage can be disabled. */ }
}

export class SessionStats {
  private startTime: number | null = null
  private last = restore()
  private frames = 0
  private micros = 0
  private prepSum = 0
  private reports = 0
  private hitches = 0
  private longest = 0
  private sendSum = 0
  private samples = 0

  get running() { return this.startTime !== null }

  start(now = Date.now()) {
    this.startTime = now
    this.frames = this.micros = this.prepSum = this.reports = 0
    this.hitches = this.longest = this.sendSum = this.samples = 0
  }

  finish(now = Date.now()) {
    if (!this.running) return
    const result = this.summary(now)
    this.startTime = null
    if (!result || (!this.frames && !this.reports && !this.hitches)) return
    this.last = result
    try { localStorage.setItem(key, JSON.stringify(result)) } catch { /* Keep it in memory. */ }
  }

  ingest(text: string) {
    if (!this.running || !text.includes('larp_gpu::host:')) return
    const report = text.match(/times between presents over (\d+) frames:.*total interval (\d+) us\b/)
    if (report) {
      const frames = Number(report[1])
      const micros = Number(report[2])
      if (Number.isSafeInteger(frames) && Number.isSafeInteger(micros) && frames > 0 && micros > 0) {
        this.frames += frames
        this.micros += micros
      }
      return
    }
    const prep = text.match(/ms\/frame \((\d+(?:\.\d+)?) ms preparing:/)
    if (prep && Number.isFinite(Number(prep[1]))) {
      this.prepSum += Number(prep[1])
      this.reports++
      return
    }
    const hitch = text.match(/hitch: frame interval exceeded threshold dt_ms=(\d+(?:\.\d+)?)(?:\s|$)/)
    if (hitch && Number.isFinite(Number(hitch[1])) && Number(hitch[1]) > 0) {
      this.hitches++
      this.longest = Math.max(this.longest, Number(hitch[1]))
      return
    }
    const detail = text.match(/submission detail for long frame .*\bprep_send_ms=(\d+(?:\.\d+)?)(?:\s|$)/)
    if (detail && Number.isFinite(Number(detail[1]))) {
      this.sendSum += Number(detail[1])
      this.samples++
    }
  }

  summary(now = Date.now()): Summary | undefined {
    if (this.startTime === null) return this.last
    return {
      duration: Math.max(0, now - this.startTime),
      fps: this.micros ? this.frames * 1e6 / this.micros : null,
      prep: this.reports ? this.prepSum / this.reports : null,
      hitches: this.hitches,
      longest: this.longest || null,
      send: this.samples ? this.sendSum / this.samples : null,
      samples: this.samples,
    }
  }
}

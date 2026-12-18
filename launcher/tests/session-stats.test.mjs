import test from 'node:test'
import assert from 'node:assert/strict'
import { SessionStats } from '../src/sessionStats.ts'

const line = message => '2026-12-18T13:56:46Z INFO larp_gpu::host: ' + message

test('session FPS totals full windows, prep samples and detailed hitches stay separate', () => {
  const stats = new SessionStats()
  stats.start(10)
  stats.ingest(line('times between presents over 120 frames: shortest 28.5 ms; total interval 4000000 us'))
  stats.ingest(line('times between presents over 60 frames: shortest 21 ms; total interval 1000000 us'))
  stats.ingest(line('30.0 fps, 33.3 ms/frame (5.0 ms preparing: copies 1.0 ms'))
  stats.ingest(line('29.0 fps, 33.3 ms/frame (3.0 ms preparing: copies 1.0 ms'))
  stats.ingest(line('hitch: frame interval exceeded threshold dt_ms=79.3 present_ms=0.1'))
  stats.ingest(line('submission detail for long frame dt_ms=79.3 prep_send_ms=2.95 send_textures_ms=1.55'))
  stats.ingest(line('hitch: frame interval exceeded threshold dt_ms=102.0 present_ms=0.1'))
  stats.ingest(line('submission detail for long frame dt_ms=102.0 prep_send_ms=1.05'))
  assert.deepEqual(stats.summary(5010), {
    duration: 5000, fps: 36, prep: 4, hitches: 2, longest: 102, send: 2, samples: 2,
  })
})

test('finish freezes metrics, next play resets, invalid records cannot fabricate a hitch', () => {
  const stats = new SessionStats()
  stats.start(0)
  stats.ingest(line('hitch: frame interval exceeded threshold dt_ms=100'))
  stats.finish(4000)
  stats.ingest(line('hitch: frame interval exceeded threshold dt_ms=200'))
  assert.equal(stats.summary(9999).longest, 100)
  assert.equal(stats.summary(9999).duration, 4000)
  stats.start(10000)
  stats.ingest('hitch: frame interval exceeded threshold dt_ms=100')
  stats.ingest(line('times between presents over 10 frames: total interval 0 us'))
  stats.ingest(line('hitch: frame interval exceeded threshold dt_ms=not-a-number'))
  assert.deepEqual(stats.summary(11000), {
    duration: 1000, fps: null, prep: null, hitches: 0, longest: null, send: null, samples: 0,
  })
})

import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'

const source = readFileSync(new URL('../src/ntc-compression.ts', import.meta.url), 'utf8')
const script = ts.transpile(source.replace(/^import .*$/gm, '').replace(/^export /gm, ''), {
  target: ts.ScriptTarget.ES2022,
})
function fixture() {
  const events = []
  const idle = { toolPath: null, phase: 'idle' }
  const picked = { toolPath: 'C:/NVIDIA/ntc-tool.exe', phase: 'idle' }
  const running = { ...picked, phase: 'running', completed: 2, total: 4 }
  const context = {
    getLanguage: () => 'en',
    esc: String,
  }
  runInNewContext(script, context)
  const actions = {
    async status() { events.push('status'); return idle },
    async choose() { events.push('choose'); return picked },
    async start() { events.push('start'); return running },
    show(status) { events.push(status) },
  }
  return { context, actions, events, idle, picked, running }
}

test('first click selects the tool and returns; only the next click starts', async () => {
  const { context, actions, events, picked, running } = fixture()
  await context.beginNtcCompression(actions)
  assert.deepEqual(events, ['status', 'choose', picked])
  assert.match(context.describe(picked), /again to start/)
  await context.beginNtcCompression({ ...actions, status: async () => picked })
  assert.deepEqual(events, ['status', 'choose', picked, 'start', running])
})

test('canceling the chooser never starts compression', async () => {
  const { context, actions, events } = fixture()
  await context.beginNtcCompression({ ...actions, choose: async () => null })
  assert.deepEqual(events, ['status'])
})

test('configured tool uses the explicit action without opening a chooser', async () => {
  const { context, actions, events, picked, running } = fixture()
  await context.beginNtcCompression({ ...actions, status: async () => picked })
  assert.deepEqual(events, ['start', running])
})

test('invalid EXE is reported without execution', async () => {
  const { context, actions, events, idle } = fixture()
  const invalid = { ...idle, phase: 'error', errorCode: 'invalid_tool' }
  await context.beginNtcCompression({ ...actions, choose: async () => invalid })
  assert.deepEqual(events.map(event => typeof event === 'object' ? event.errorCode : event), ['status', 'invalid_tool'])
  assert.match(context.describe(invalid), /not a supported NVIDIA NTC compression tool/)
  context.getLanguage = () => 'ru'
  assert.match(context.describe(invalid), /не подходит для сжатия NVIDIA NTC/)
  assert.match(context.compressTexturesButton(), /Сжать текстуры/)
})

test('ongoing backend job is shown without a second execution and includes counts', async () => {
  const { context, actions, events, running } = fixture()
  await context.beginNtcCompression({ ...actions, status: async () => running })
  assert.deepEqual(events, [running])
  assert.match(context.describe(running), /2\/4/)
})

test('index-export failure does not hide the pack result or claim an updated index', () => {
  const { context, picked } = fixture()
  const finished = { ...picked, phase: 'complete', packed: 3, rejected: 2 }
  assert.match(context.describe({ ...finished, indexExported: false }), /Packed: 3\. Rejected: 2\. Could not update/)
  assert.match(context.describe({ ...finished, indexExported: true }), /reference-v1\.ntci updated\./)
})

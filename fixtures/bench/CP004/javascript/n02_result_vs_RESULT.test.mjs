import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import test from 'node:test'
import {
  createShellProbeNonce,
  parseShellProbeResult,
  runShellProbe,
} from './run-terminal-shell-probe.mjs'

const RESULT = {
  caseName: 'cat-eof',
  durationMs: 42,
  error: null,
  inputEvents: [
    { kind: 'text', bytes: 14, dataHex: '6361742d656f662d70726f62650d' },
    { kind: 'text', bytes: 1, dataHex: '04' },
  ],
  ok: true,
  trace: ['ready', 'pass'],
}


test('runner passes a dedicated case and result path to the gated binary', async () => {
  const child = new EventEmitter()
  child.kill = signal => queueMicrotask(() => child.emit('close', 0, signal))
  const calls = []
  const dependencies = {
    access: async () => {},
    clearTimeout,
    mkdtemp: async () => '/tmp/shell-probe-test',
    now: Date.now,
    platform: 'darwin',
    readFile: async () => JSON.stringify(RESULT),
    rm: async (...args) => calls.push(['rm', ...args]),
    setTimeout,
    spawn: (command, args, options) => {
      calls.push(['spawn', command, args, options])
      return child
    },
    tempDirectory: '/tmp',
    writeFile: async (...args) => calls.push(['writeFile', ...args]),
  }
  const result = await runShellProbe({
    cwd: '/workspace/terminal',
    env: { KEEP_ME: 'yes', PROMPT_COMMAND: 'must-clear' },
    skipBuild: true,
    targetDirectory: '/workspace/target',
    dependencies,
  })
  assert.deepEqual(result, RESULT)
  const spawnCall = calls.find(call => call[0] === 'spawn')
  assert.equal(spawnCall?.[1], '/workspace/target/debug/terminal')
  assert.equal(spawnCall?.[3].env.KEEP_ME, 'yes')
  assert.equal(spawnCall?.[3].env.PROMPT_COMMAND, undefined)
  assert.equal(spawnCall?.[3].env.TERMINAL_SHELL_PROBE, '1')
  assert.equal(spawnCall?.[3].env.TERMINAL_SHELL_PROBE_CASE, 'cat-eof')
  assert.match(spawnCall?.[3].env.TERMINAL_SHELL_PROBE_NONCE, /^shell_[A-Za-z0-9_-]{24}$/)
  assert.equal(
    spawnCall?.[3].env.TERMINAL_SHELL_PROBE_RESULT_PATH,
    '/tmp/shell-probe-test/result.json',
  )
  assert.deepEqual(calls.at(-1), [
    'rm',
    '/tmp/shell-probe-test',
    { recursive: true, force: true, maxRetries: 20, retryDelay: 100 },
  ])
})

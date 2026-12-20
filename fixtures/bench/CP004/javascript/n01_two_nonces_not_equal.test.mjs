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

test('shell probe nonces are per-run safe values', () => {
  const first = createShellProbeNonce()
  const second = createShellProbeNonce()
  assert.match(first, /^shell_[A-Za-z0-9_-]{24}$/)
  assert.match(second, /^shell_[A-Za-z0-9_-]{24}$/)
  assert.notEqual(first, second)
})

import { expect, onTestFinished, test, vi } from 'vitest'

// skipped since this might cause a weird OOM on CI
test.skip(`node fetch timeouts with fake queueMicrotask`, async () => {
  vi.useFakeTimers({ toFake: ['queueMicrotask'] })
  onTestFinished(() => {
    vi.useRealTimers()
  })
  expect(
    await Promise.race([
      new Promise((r) => setTimeout(r, 200, 'timeout')),
      Response.json('ok').json(),
    ]),
  ).toBe('timeout')
})

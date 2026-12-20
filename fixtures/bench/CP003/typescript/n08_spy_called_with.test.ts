import { afterEach, describe, expect, it, vi } from 'vitest'
import { trackPageView } from '../src/analytics'

describe('trackPageView', () => {
  afterEach(() => vi.restoreAllMocks())

  it('sends a beacon with the path', () => {
    const beacon = vi.spyOn(navigator, 'sendBeacon').mockReturnValue(true)
    trackPageView('/pricing')
    expect(beacon).toHaveBeenCalledWith('/collect', expect.stringContaining('"path":"/pricing"'))
  })
})

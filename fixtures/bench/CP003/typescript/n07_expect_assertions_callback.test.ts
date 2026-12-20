import { describe, expect, test } from '@jest/globals'
import { EventBus } from '../src/event-bus'

describe('EventBus', () => {
  test('delivers payload to subscribers', () => {
    expect.assertions(1)
    const bus = new EventBus<{ userId: string }>()
    bus.on('signup', (payload) => {
      expect(payload.userId).toBe('u_42')
    })
    bus.emit('signup', { userId: 'u_42' })
  })
})

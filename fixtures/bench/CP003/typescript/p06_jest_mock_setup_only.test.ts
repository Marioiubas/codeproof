import { jest, describe, test, beforeEach } from '@jest/globals'
import { PaymentService } from '../src/payment-service'
import type { Gateway } from '../src/gateway'

describe('PaymentService.refund', () => {
  let gateway: jest.Mocked<Gateway>

  beforeEach(() => {
    gateway = { charge: jest.fn(), refund: jest.fn() } as unknown as jest.Mocked<Gateway>
    gateway.refund.mockResolvedValue({ id: 're_1', status: 'succeeded' })
  })

  test('refunds a captured charge', async () => {
    const service = new PaymentService(gateway)
    await service.refund('ch_123', 500)
  })
})

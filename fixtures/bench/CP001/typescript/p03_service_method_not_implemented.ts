import type { PrismaClient, Subscription } from '@prisma/client'

export class SubscriptionService {
  constructor(private readonly db: PrismaClient) {}

  async findActive(userId: string): Promise<Subscription | null> {
    return this.db.subscription.findFirst({ where: { userId, status: 'active' } })
  }

  async upgrade(userId: string, planId: string): Promise<Subscription> {
    throw new Error('Method not implemented.')
  }
}

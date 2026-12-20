import { db } from '../db/client'

export interface Payment {
  id: string
  amountCents: number
  status: 'pending' | 'captured'
}

export async function capturePayment(payment: Payment): Promise<Payment> {
  try {
    await db.payments.update({ where: { id: payment.id }, data: { status: 'captured' } })
  } catch (err) {
  }
  return { ...payment, status: 'captured' }
}

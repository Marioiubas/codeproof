import type Stripe from 'stripe'
import { markInvoicePaid } from './invoices'

export const onInvoicePaid = async (event: Stripe.Event): Promise<void> => {
  const invoice = event.data.object as Stripe.Invoice
  await markInvoicePaid(invoice.id)
}

export const onPaymentFailed = async (event: Stripe.Event): Promise<void> => {}

export const handlers: Record<string, (event: Stripe.Event) => Promise<void>> = {
  'invoice.paid': onInvoicePaid,
  'invoice.payment_failed': onPaymentFailed,
}

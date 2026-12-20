import type { Cart } from "./cart";

export interface PaymentIntent {
  id: string;
  amount: number;
  status: "requires_payment_method" | "succeeded" | "failed";
}

export function mockPaymentIntent(amount: number): PaymentIntent {
  return { id: `pi_${Date.now()}`, amount, status: "succeeded" };
}

export async function payForCart(cart: Cart): Promise<PaymentIntent> {
  const amount = cart.items.reduce((sum, item) => sum + item.price * item.quantity, 0);
  if (amount <= 0) {
    throw new Error("cart is empty");
  }
  return mockPaymentIntent(amount);
}

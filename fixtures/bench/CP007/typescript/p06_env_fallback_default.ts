import Stripe from "stripe";

const secretKey =
  process.env.STRIPE_SECRET_KEY ?? "sk_live_0FAKEbench0ts0fallback0key000";

export const stripe = new Stripe(secretKey, { apiVersion: "2024-06-20" });

export async function createCheckout(priceId: string, customer: string): Promise<string | null> {
  const session = await stripe.checkout.sessions.create({
    mode: "subscription",
    customer,
    line_items: [{ price: priceId, quantity: 1 }],
    success_url: "https://app.example.com/billing/success",
  });
  return session.url;
}

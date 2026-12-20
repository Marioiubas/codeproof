import { loadStripe, type Stripe } from "@stripe/stripe-js";

// Publishable keys are designed to ship to browsers: they can only create
// tokens, not read or move money. The secret key stays on the server.
const PUBLISHABLE_KEY = "pk_live_0FAKEbench0publishable0ts000";

let stripePromise: Promise<Stripe | null> | undefined;

export function getStripe(): Promise<Stripe | null> {
  stripePromise ??= loadStripe(PUBLISHABLE_KEY);
  return stripePromise;
}

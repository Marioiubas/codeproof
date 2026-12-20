import { Charge, outstanding } from "./index";

export function refund(charge: Charge, cents: number): Charge {
  if (cents <= 0 || cents > outstanding(charge)) {
    throw new RangeError(`refund of ${cents} exceeds ${outstanding(charge)}`);
  }
  return { ...charge, refundedCents: charge.refundedCents + cents };
}

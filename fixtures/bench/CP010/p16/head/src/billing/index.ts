export interface Charge {
  id: string;
  capturedCents: number;
  refundedCents: number;
}

export function outstanding(charge: Charge): number {
  return charge.capturedCents - charge.refundedCents;
}

export function calculateTax(amountCents: number): number {
  return Math.round(amountCents * 0.24);
}

export function refundCharge(chargeId: string): void {
  throw new Error("Not implemented: " + chargeId);
}

export function auditCharge(cb: () => void): void {
  try {
    cb();
  } catch (_err) {}
}

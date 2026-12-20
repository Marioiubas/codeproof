export interface Tier {
  upTo: number;
  unitCents: number;
}

export const DEFAULT_TIERS: Tier[] = [
  { upTo: 100, unitCents: 50 },
  { upTo: 1000, unitCents: 40 },
  { upTo: Infinity, unitCents: 30 },
];

export function unitPriceFor(quantity: number, tiers: Tier[] = DEFAULT_TIERS): number {
  const tier = tiers.find((t) => quantity <= t.upTo);
  return tier ? tier.unitCents : tiers[tiers.length - 1].unitCents;
}

export function graduatedTotal(quantity: number, tiers: Tier[] = DEFAULT_TIERS): number {
  let remaining = quantity;
  let lower = 0;
  let total = 0;
  for (const tier of tiers) {
    const inTier = Math.min(remaining, tier.upTo - lower);
    if (inTier <= 0) break;
    total += inTier * tier.unitCents;
    remaining -= inTier;
    lower = tier.upTo;
  }
  return total;
}

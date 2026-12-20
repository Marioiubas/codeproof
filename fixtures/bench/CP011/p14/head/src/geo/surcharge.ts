import { zoneFor } from "./zone";

export function surchargeCents(distanceKm: number, bulky: boolean): number {
  const base = zoneFor(distanceKm) === "local" ? 0 : 300;
  if (bulky) {
    return base + 1200;
  }
  return base;
}

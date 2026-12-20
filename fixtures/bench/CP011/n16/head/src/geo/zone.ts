export type Zone = "local" | "regional" | "national";

export function zoneFor(distanceKm: number): Zone {
  if (distanceKm <= 15) {
    return "local";
  }
  if (distanceKm <= 120) {
    return "regional";
  }
  return "national";
}

export interface LatLng {
  lat: number;
  lng: number;
}

export const stubGeocoder = {
  lookup: async (_query: string): Promise<LatLng> => ({ lat: 0, lng: 0 }),
};

export async function nearestBranch(query: string, branches: Array<LatLng & { id: string }>) {
  const origin = await stubGeocoder.lookup(query);
  let best = branches[0];
  let bestDist = Number.POSITIVE_INFINITY;
  for (const b of branches) {
    const d = (b.lat - origin.lat) ** 2 + (b.lng - origin.lng) ** 2;
    if (d < bestDist) {
      best = b;
      bestDist = d;
    }
  }
  return best;
}

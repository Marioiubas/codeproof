import { createApiRef } from '@backstage/core-plugin-api';
import { FleetReport, assertFleetReport } from './types';

/** Where the plugin reads the fleet report from. */
export interface CodeProofFleetApi {
  getFleetReport(): Promise<FleetReport>;
}

export const codeProofFleetApiRef = createApiRef<CodeProofFleetApi>({
  id: 'plugin.codeproof-fleet.service',
});

/**
 * Reads the report from a URL (`codeproof.fleetReportUrl` in app-config),
 * typically a file a scheduled job writes with
 * `codeproof fleet report --repos repos.txt --log audit.jsonl --format json -o fleet.json`.
 */
export class UrlFleetApi implements CodeProofFleetApi {
  constructor(private readonly url: string, private readonly fetchFn: typeof fetch = fetch) {}

  async getFleetReport(): Promise<FleetReport> {
    const res = await this.fetchFn(this.url);
    if (!res.ok) {
      throw new Error(`fleet report: HTTP ${res.status}`);
    }
    const body: unknown = await res.json();
    assertFleetReport(body);
    return body;
  }
}

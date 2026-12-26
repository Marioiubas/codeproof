// Types of `codeproof fleet report --format json` (schema codeproof-fleet/1).
// Kept in step with ../fleet-report.schema.json; CodeProof's CI checks that
// every property the schema names appears here.

export type Verdict = 'pass' | 'fail' | 'inconclusive' | 'info';
export type Anchor = 'log' | 'signed' | 'self-reported';

export interface FleetPoint {
  generated_at: string;
  file: string;
  verdict: Verdict;
  checks: number;
  passed: number;
  pass_rate: number | null;
  integrity: 'signed' | 'sealed' | 'unverified' | 'broken';
  /** Absent in reports from CodeProof before 0.34. */
  digest?: string;
  anchor?: Anchor;
  log_seq?: number;
  /** What the report is about. Absent before 1.0.0-rc.7. */
  subject?: { kind: string; name: string; version?: string; digest?: string };
}

export interface FleetRepository {
  name: string;
  directory: string;
  latest: FleetPoint | null;
  trend: Verdict[];
  pass_rate_change: number | null;
  history: FleetPoint[];
  skipped: string[];
  /** What decided `latest`: only `log` and `signed` are anchored. */
  latest_basis?: Anchor;
  unanchored?: number;
  /** The subjects, when reports of one kind are about more than one. */
  other_subjects?: string[];
}

export interface FleetReport {
  schema: 'codeproof-fleet/1';
  generated_at: string;
  repositories: FleetRepository[];
  summary: Record<string, number>;
}

/** Throws unless `v` is a fleet report this plugin understands. */
export function assertFleetReport(v: unknown): asserts v is FleetReport {
  const r = v as FleetReport;
  if (!r || r.schema !== 'codeproof-fleet/1' || !Array.isArray(r.repositories)) {
    throw new Error('not a CodeProof fleet report (schema codeproof-fleet/1)');
  }
}

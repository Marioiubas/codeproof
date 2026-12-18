# CodeProof fleet plugin for Backstage

Shows `codeproof fleet report --format json` as a page: one row per
repository with its latest verdict, pass rate, change, integrity, what
decided "latest", and the verdict trend.

## Produce the report

Run on a schedule (a CI job, a cron) where the stored reports and the audit
log are readable, and publish the file where Backstage can fetch it:

```sh
codeproof fleet report --repos repos.txt --log audit.jsonl --format json -o fleet.json
```

With `--log`, "latest" is the report the most recent logged gate decision
cited; with `--evidence-key` instead, the newest report whose seal that key
signed. Without either, each report's own `generated_at` decides, which a
stale report can fake. The page shows the basis in the "Latest decided by"
column.

## Install

```sh
yarn --cwd packages/app add @codeproof/backstage-plugin-fleet
```

`app-config.yaml`:

```yaml
codeproof:
  fleetReportUrl: https://reports.example.internal/codeproof/fleet.json
```

`packages/app/src/App.tsx`:

```tsx
import { CodeProofFleetPage } from '@codeproof/backstage-plugin-fleet';
// ...
<Route path="/codeproof" element={<CodeProofFleetPage />} />
```

## Contract

`fleet-report.schema.json` is the JSON Schema of the report (schema
`codeproof-fleet/1`). CodeProof's test suite validates real `fleet report`
output against it and checks that `src/types.ts` names every property, so
the plugin and the CLI cannot drift apart silently. Within
`codeproof-fleet/1`, fields may be added, never removed or renamed.

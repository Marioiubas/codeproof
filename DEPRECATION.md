# Deprecation policy

CodeProof's outputs are read by other programs: CI jobs, SARIF viewers,
Intelligence OS, auditors holding old decision records. Since 0.35 these are
contracts, and they change only in the ways this page allows.

## What is covered

- Every artifact with a schema under [`schemas/`](schemas/): verification
  report (of one project), acceptance report, gate decision, policy, approval, pack manifest
  and bundle, transparency-log entry and checkpoint, fleet report, and the
  Intelligence OS envelope. `codeproof schema --list` names them and the
  field that carries each one's version.
- The exit codes in [docs/EXIT_CODES.md](docs/EXIT_CODES.md).
- Command names and flags, and the rule ids `CP001`…`CP101`.
- The supported library modules listed in the `codeproof` crate
  documentation (`codeproof::api` and the modules it names). Modules marked
  `#[doc(hidden)]` are internal and may change in any release.

## The rules

1. **Nothing is removed without warning.** Anything deprecated keeps working,
   and prints a warning on stderr when used, for **at least two minor
   releases** after the one that deprecated it. A feature deprecated in 0.35
   is removed no earlier than 0.37.
2. **Removal is named.** A release that removes something says so under
   "Removed" in [CHANGELOG.md](CHANGELOG.md), with the release that
   deprecated it.
3. **Artifacts are read, or refused by version.** A release reads every
   artifact version it ever wrote within the current major format, and
   refuses a newer or unknown format with a message naming that version.
   It never guesses at a format it does not know. The suite tests one
   artifact of every kind written by releases 0.23, 0.27, 0.31 to 0.35
   and 0.39 (`fixtures/compat/`), each made by that release's own binary.
   There is no fixture from 0.24 to 0.26, 0.28 to 0.30 or 0.36 to 0.38,
   and none of a verification report older than 0.23: those formats are
   covered only by the schema version each artifact names.
4. **Formats change only with their version.** Any change to a format, even
   a new optional field, gets a new version: several formats are sealed by a
   digest over their known fields, and several reject unknown fields, so an
   older release cannot safely ignore a field it does not know. Under rule 3
   it refuses the newer version by name instead. A change that older readers
   cannot read (removing, renaming or repurposing a field) is announced here
   first and deprecated under rule 1.
5. **The library follows semver.** Before 1.0 a minor release may change
   the supported library API; the changelog lists every such change.
   `cargo semver-checks` compares each pull request with the latest release
   tag in CI.

## Current deprecations

None.

## Removed

| What | Deprecated in | Removed no earlier than | Removed in | Use instead |
|---|---|---|---|---|
| `export intelos --detail v1alpha1` (`detail.spec` = `intelligence.os/evidence/v1alpha1`) | 0.35 | 0.37 | 1.0.0-rc.1 | `--detail v1`, the default |
| `export intelos --detail v1beta1` (`detail.spec` = `intelligence.os/evidence/v1beta1`) | 0.35 | 0.37 | 1.0.0-rc.1 | `--detail v1`, the default: the same content under its final name |

Envelopes already written with either detail version remain readable
(`Envelope::validate` accepts them); only writing them was removed.

Outputs without a schema yet, and so not covered by rule 3: the workspace
report (`verify --format json` at a workspace root), attestations, the pack
index and lock, the golden lock, and `scan`/`mutate --format json`.

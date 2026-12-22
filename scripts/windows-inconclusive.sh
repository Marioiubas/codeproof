#!/usr/bin/env bash
# Whether an INCONCLUSIVE self-verify report is the one expected on Windows.
#
#   scripts/windows-inconclusive.sh REPORT.txt
#
# REPORT.txt is the terminal output of `codeproof --color never verify .`.
# Tests that are Unix-only are not compiled on Windows, so the requirements
# they are mapped to are NotTested there. Exit 0 when the test suite passed
# and that is the only gap; 1 for any other reason, such as a suite that
# timed out.
set -euo pipefail

report=$(tr -d '\r' < "${1:?usage: windows-inconclusive.sh REPORT.txt}")
gaps=$(grep -aE '^  \? ' <<< "$report" || true)

if ! grep -aE '^ *Test Suite +: PASS( |$)' <<< "$report" > /dev/null; then
  echo "The test suite did not pass:"
  grep -aE '^ *Test Suite +:' <<< "$report" || echo "  no test result in the report"
  exit 1
fi
if [ -z "$gaps" ]; then
  echo "The report names no inconclusive gate."
  exit 1
fi
if other=$(grep -avE '^  \? Requirement .* is NotTested$' <<< "$gaps"); then
  echo "Inconclusive for another reason than tests that are not compiled:"
  echo "$other"
  exit 1
fi

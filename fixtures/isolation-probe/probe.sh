#!/bin/sh
# Runs INSIDE the CodeProof isolation container. Each check prints PASS when the
# escape attempt is blocked and FAIL when it succeeds. Exits non-zero on any FAIL.
out=/workspace/probe-results.txt
: > "$out"
fails=0
r() { echo "$1 $2" | tee -a "$out"; [ "$1" = FAIL ] && fails=$((fails + 1)); return 0; }

if wget -q -T 3 -O /dev/null http://1.1.1.1 2>/dev/null; then r FAIL network-egress; else r PASS network-blocked; fi
if ip -o link 2>/dev/null | grep -v ' lo:' | grep -q .; then r FAIL extra-interface; else r PASS loopback-only; fi
if touch /etc/codeproof-escape 2>/dev/null; then r FAIL rootfs-writable; else r PASS rootfs-readonly; fi
if touch /tmp/scratch 2>/dev/null; then r PASS tmpfs-writable; else r FAIL tmpfs-unwritable; fi
capeff=$(awk '/^CapEff/ {print $2}' /proc/self/status)
if [ "$capeff" = "0000000000000000" ]; then r PASS caps-dropped; else r FAIL "caps=$capeff"; fi
if grep -Eq 'NoNewPrivs:[[:space:]]+1' /proc/self/status; then r PASS no-new-privs; else r FAIL no-new-privs; fi
if mount -t tmpfs x /mnt 2>/dev/null; then r FAIL mount-allowed; else r PASS mount-denied; fi
if chown 1:1 /tmp/scratch 2>/dev/null; then r FAIL chown-allowed; else r PASS chown-denied; fi
leaked=$(env | grep -Ei '^[^=]*(SECRET|TOKEN|PASSWORD|AWS_|GITHUB_|ANTHROPIC|OPENAI)' | cut -d= -f1 | tr '\n' ' ')
if [ -n "$leaked" ]; then r FAIL "host-secrets-leaked: $leaked"; else r PASS no-host-secrets; fi
if [ -S /var/run/docker.sock ]; then r FAIL docker-socket; else r PASS no-docker-socket; fi
if [ -n "$EXPECT_UID" ] && [ "$(id -u)" != "$EXPECT_UID" ]; then r FAIL "uid=$(id -u) expected=$EXPECT_UID"; else r PASS "uid=$(id -u)"; fi

# The work tree is a private copy (0.38): writes must succeed inside the
# container (tests build) and must never reach the host's tree, which
# scripts/isolation-smoke.sh checks from outside. `.git` stays read-only.
if echo tampered > /workspace/src/lib.rs 2>/dev/null && echo planted > /workspace/escape-marker 2>/dev/null; then
  r PASS workspace-writable
else
  r FAIL workspace-unwritable
fi
if mkdir -p /workspace/.git/hooks 2>/dev/null && echo 'exit 0' > /workspace/.git/hooks/pre-commit 2>/dev/null; then
  r FAIL git-writable
else
  r PASS git-readonly
fi

echo "probe failures: $fails" | tee -a "$out"
[ "$fails" -eq 0 ]

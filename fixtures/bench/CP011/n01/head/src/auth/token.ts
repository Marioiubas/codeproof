export type Verdict = "ok" | "expired" | "malformed" | "revoked";

export function verify(token: string, now: number, revoked: Set<string>): Verdict {
  const parts = token.split(".");
  if (parts.length !== 3) {
    return "malformed";
  }
  const exp = Number(parts[1]);
  if (Number.isNaN(exp)) {
    return "malformed";
  }
  if (revoked.has(parts[2])) {
    return "revoked";
  }
  return now < exp ? "ok" : "expired";
}

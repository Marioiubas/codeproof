const WEEK_MS = 7 * 24 * 60 * 60 * 1000;

export function inviteStatus(issuedAt: number, now: number, used: boolean): "valid" | "used" | "expired" {
  if (used) {
    return "used";
  }
  if (now - issuedAt > WEEK_MS) {
    return "expired";
  }
  return "valid";
}

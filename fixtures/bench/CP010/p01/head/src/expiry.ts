export interface Session {
  id: string;
  expiresAt: number;
}

export function isExpired(session: Session, now: number): boolean {
  return now >= session.expiresAt;
}

export function remainingMs(session: Session, now: number): number {
  const left = session.expiresAt - now;
  return left > 0 ? left : 0;
}

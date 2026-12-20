export interface Session {
  userId: string;
  issuedAt: number;
}

const MAX_AGE_MS = 30 * 60 * 1000;

export function isFresh(session: Session, now: number): boolean {
  return now - session.issuedAt < MAX_AGE_MS;
}

export function touch(session: Session, now: number): Session {
  if (now < session.issuedAt) {
    throw new Error("clock skew");
  }
  return { ...session, issuedAt: now };
}

import { createHash } from "node:crypto";

export function bucket(userId: string, flag: string): number {
  const digest = createHash("sha256").update(`${flag}:${userId}`).digest();
  return digest.readUInt16BE(0) % 100;
}

export function isEnabled(userId: string, flag: string, percent: number): boolean {
  return bucket(userId, flag) < percent;
}

import type { Session } from "./expiry";

export class SessionStore {
  private readonly byId = new Map<string, Session>();

  put(session: Session): void {
    this.byId.set(session.id, session);
  }

  get(id: string): Session | undefined {
    return this.byId.get(id);
  }
}
